use super::{
    ARRAY_FILTER_MAP_CODEGEN, StdlibFn, Type, array_of, fun, map_of, option_of, record_of,
    result_of, stdlib_fn, tv,
};

#[rustfmt::skip]
pub fn register(fns: &mut Vec<StdlibFn>) {
    let t = tv(0);
    let u = tv(1);

    fns.extend([
        stdlib_fn!("Array", "eq", [array_of(t.clone()), array_of(t.clone())], Type::Bool, "__tangiEq($0, $1)"),
        stdlib_fn!("Array", "sort", [array_of(Type::Number)], array_of(Type::Number), "[...$0].sort((a, b) => a - b)"),
        stdlib_fn!("Array", "sortBy", [array_of(t.clone()), fun(vec![t.clone()], Type::TsUnion(vec![Type::Number, Type::String]))], array_of(t.clone()), "(<$T extends unknown>($array: readonly $T[], $key: ($item: $T) => number | string): $T[] => [...$array].sort(($a, $b) => { const $left = $key($a); const $right = $key($b); return $left < $right ? -1 : $left > $right ? 1 : 0; }))($0, $1)"),
        stdlib_fn!("Array", "sortWith", [array_of(t.clone()), Type::TsUnion(vec![fun(vec![t.clone(), t.clone()], Type::Number), array_of(fun(vec![t.clone(), t.clone()], Type::Number))])], array_of(t.clone()), "(<$T extends unknown>($array: readonly $T[], $compare: (($a: $T, $b: $T) => number) | ReadonlyArray<($a: $T, $b: $T) => number>): $T[] => [...$array].sort(($a, $b) => { if (typeof $compare === 'function') return $compare($a, $b); for (const $key of $compare) { const $order = $key($a, $b); if ($order !== 0) return $order; } return 0; }))($0, $1)"),
        stdlib_fn!("Array", "map", [array_of(t.clone()), fun(vec![t.clone()], u.clone())], array_of(u.clone()), "$0.map($1)"),
        stdlib_fn!("Array", "filter", [array_of(t.clone()), fun(vec![t.clone()], Type::Bool)], array_of(t.clone()), "$0.filter($1)"),
        stdlib_fn!("Array", "count", [array_of(t.clone()), fun(vec![t.clone()], Type::Bool)], Type::Number, "(<$T extends unknown>($array: readonly $T[], $test: ($item: $T) => boolean) => $array.reduce<number>(($total, $item) => $test($item) ? $total + 1 : $total, 0))($0, $1)"),
        stdlib_fn!("Array", "find", [array_of(t.clone()), fun(vec![t.clone()], Type::Bool)], option_of(t.clone()), "$0.find($1)"),
        stdlib_fn!("Array", "findMap", [array_of(t.clone()), fun(vec![t.clone()], option_of(u.clone()))], option_of(u.clone()), "(<$T, $U,>($array: readonly $T[], $mapper: ($item: $T) => $U | undefined): $U | undefined => { for (const $item of $array) { const $mapped = $mapper($item); if ($mapped !== undefined) return $mapped; } return undefined; })($0, $1)"),
        stdlib_fn!("Array", "findIndex", [array_of(t.clone()), fun(vec![t.clone()], Type::Bool)], option_of(Type::Number), "(() => { const _i = $0.findIndex($1); return _i === -1 ? undefined : _i; })()"),
        stdlib_fn!("Array", "flatMap", [array_of(t.clone()), fun(vec![t.clone()], array_of(u.clone()))], array_of(u.clone()), "$0.flatMap($1)"),
        stdlib_fn!("Array", "at", [array_of(t.clone()), Type::Number], option_of(t.clone()), "$0.at($1)"),
        stdlib_fn!("Array", "contains", [array_of(t.clone()), t.clone()], Type::Bool, "$0.some((_item) => __tangiEq(_item, $1))"),
        stdlib_fn!("Array", "indexOf", [array_of(t.clone()), t.clone()], option_of(Type::Number), "(() => { let $index: number | undefined; $0.some(($item, $i) => { if (!__tangiEq($item, $1)) return false; $index = $i; return true; }); return $index; })()"),
        stdlib_fn!("Array", "head", [array_of(t.clone())], option_of(t.clone()), "$0[0]"),
        stdlib_fn!("Array", "last", [array_of(t.clone())], option_of(t.clone()), "$0[$0.length - 1]"),
        stdlib_fn!("Array", "take", [array_of(t.clone()), Type::Number], array_of(t.clone()), "$0.slice(0, $1)"),
        stdlib_fn!("Array", "drop", [array_of(t.clone()), Type::Number], array_of(t.clone()), "$0.slice($1)"),
        stdlib_fn!("Array", "reverse", [array_of(t.clone())], array_of(t.clone()), "[...$0].reverse()"),
        stdlib_fn!("Array", "reduce", [array_of(t.clone()), fun(vec![u.clone(), t.clone()], u.clone()), u.clone()], u.clone(), "$0.reduce($1, $2)"),
        stdlib_fn!("Array", "length", [array_of(t.clone())], Type::Number, "$0.length"),
        stdlib_fn!("Array", "concat", [array_of(t.clone()), array_of(t.clone())], array_of(t.clone()), "[...$0, ...$1]"),
        stdlib_fn!("Array", "append", [array_of(t.clone()), t.clone()], array_of(t.clone()), "[...$0, $1]"),
        stdlib_fn!("Array", "prepend", [array_of(t.clone()), t.clone()], array_of(t.clone()), "[$1, ...$0]"),
        stdlib_fn!("Array", "any", [array_of(t.clone()), fun(vec![t.clone()], Type::Bool)], Type::Bool, "$0.some($1)"),
        stdlib_fn!("Array", "all", [array_of(t.clone()), fun(vec![t.clone()], Type::Bool)], Type::Bool, "$0.every($1)"),
        stdlib_fn!("Array", "sum", [array_of(Type::Number)], Type::Number, "$0.reduce((a, b) => a + b, 0)"),
        stdlib_fn!("Array", "join", [array_of(Type::String), Type::String], Type::String, "$0.join($1)"),
        stdlib_fn!("Array", "isEmpty", [array_of(t.clone())], Type::Bool, "$0.length === 0"),
        stdlib_fn!("Array", "chunk", [array_of(t.clone()), Type::Number], array_of(array_of(t.clone())), "(() => { const $array = $0; const $size = $1; const $chunks: Array<Array<(typeof $array)[number]>> = []; if (!Number.isInteger($size) || $size <= 0) return $chunks; for (let $index = 0; $index < $array.length; $index += $size) $chunks.push($array.slice($index, $index + $size)); return $chunks; })()"),
        stdlib_fn!("Array", "unique", [array_of(t.clone())], array_of(t.clone()), "[...new Set($0)]"),
        stdlib_fn!("Array", "uniqueBy", [array_of(t.clone()), fun(vec![t.clone()], u.clone())], array_of(t.clone()), "(() => { const _a = $0; const _f = $1; const _s = new Set(); return _a.filter(_v => { const _k = _f(_v); if (_s.has(_k)) return false; _s.add(_k); return true; }); })()"),
        stdlib_fn!("Array", "groupBy", [array_of(t.clone()), fun(vec![t.clone()], Type::String)], record_of(Type::String, array_of(t.clone())), "Object.groupBy($0, $1)"),
        stdlib_fn!("Array", "toMap", [array_of(t.clone()), fun(vec![t.clone()], Type::Tuple(vec![u.clone(), tv(2)]))], map_of(u.clone(), tv(2)), "(<T, K, V>($items: readonly T[], $pair: (item: T) => readonly [K, V]) => { const $map = new Map<K, V>(); $items.forEach(item => { const [key, value] = $pair(item); $map.set(key, value); }); return $map; })($0, $1)"),
        stdlib_fn!("Array", "indexBy", [array_of(t.clone()), fun(vec![t.clone()], u.clone())], map_of(u.clone(), t.clone()), "(<T, K>($items: readonly T[], $key: (item: T) => K) => { const $map = new Map<K, T>(); $items.forEach(item => $map.set($key(item), item)); return $map; })($0, $1)"),
        stdlib_fn!("Array", "zip", [array_of(t.clone()), array_of(u.clone())], array_of(Type::Tuple(vec![t.clone(), u.clone()])), "(() => { const $array = $0; const $other = $1; const $count = Math.min($array.length, $other.length); const $pairs = []; for (let $index = 0; $index < $count; $index++) $pairs.push([$array[$index], $other[$index]] as [(typeof $array)[number], (typeof $other)[number]]); return $pairs; })()"),
        stdlib_fn!("Array", "from", [array_of(t.clone()), fun(vec![t.clone(), Type::Number], u.clone())], array_of(u.clone()), "Array.from($0, $1)"),
        stdlib_fn!("Array", "mapResult", [array_of(t.clone()), fun(vec![t.clone()], result_of(u.clone(), tv(2)))], result_of(array_of(u.clone()), tv(2)), "(() => { const _a = $0; const _f = $1; const _r = []; for (const _v of _a) { const _res = _f(_v); if (!_res.ok) return _res; _r.push(_res.value); } return { ok: true as const, value: _r }; })()"),
        stdlib_fn!("Array", "filterMap", [array_of(t.clone()), fun(vec![t.clone()], option_of(u.clone()))], array_of(u.clone()), ARRAY_FILTER_MAP_CODEGEN),
        stdlib_fn!("Array", "partition", [array_of(t.clone()), fun(vec![t.clone()], Type::Bool)], Type::Tuple(vec![array_of(t.clone()), array_of(t.clone())]), "(() => { const _a = $0; const _f = $1; const _t: (typeof _a)[number][] = []; const _u: (typeof _a)[number][] = []; for (const _v of _a) { (_f(_v) ? _t : _u).push(_v); } return [_t, _u] satisfies [unknown, unknown]; })()"),
        stdlib_fn!("Array", "partitionMap", [array_of(t.clone()), fun(vec![t.clone()], result_of(u.clone(), tv(2)))], Type::Tuple(vec![array_of(u.clone()), array_of(tv(2))]), "(<$T, $U, $E,>($array: readonly $T[], $mapper: ($item: $T) => { ok: true; value: $U } | { ok: false; error: $E }): [$U[], $E[]] => { const $values: $U[] = []; const $errors: $E[] = []; $array.forEach(($item) => { const $result = $mapper($item); if ($result.ok) $values.push($result.value); else $errors.push($result.error); }); return [$values, $errors]; })($0, $1)"),
        stdlib_fn!("Array", "flatten", [array_of(array_of(t.clone()))], array_of(t.clone()), "$0.flat()"),
        stdlib_fn!("Array", "findLast", [array_of(t.clone()), fun(vec![t.clone()], Type::Bool)], option_of(t.clone()), "$0.findLast($1)"),
        stdlib_fn!("Array", "takeWhile", [array_of(t.clone()), fun(vec![t.clone()], Type::Bool)], array_of(t.clone()), "(() => { const _a = $0; const _f = $1; const _r = []; for (const _v of _a) { if (!_f(_v)) break; _r.push(_v); } return _r; })()"),
        stdlib_fn!("Array", "dropWhile", [array_of(t.clone()), fun(vec![t.clone()], Type::Bool)], array_of(t.clone()), "(() => { const _a = $0; const _f = $1; let _i = 0; while (_i < _a.length && _f(_a[_i])) _i++; return _a.slice(_i); })()"),
        stdlib_fn!("Array", "intersperse", [array_of(t.clone()), t.clone()], array_of(t.clone()), "(() => { const _a = $0; const _s = $1; const _r = []; for (let _i = 0; _i < _a.length; _i++) { if (_i > 0) _r.push(_s); _r.push(_a[_i]); } return _r; })()"),
    ]);
}
