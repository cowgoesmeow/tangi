equal(partitioned([], () => { throw Error('empty'); }), [[], []]);
equal(folded([], () => { throw Error('empty'); }), 10);
const xs = [2, 1, 2];
equal(partitioned(xs, n => n === 2), [[2, 2], [1]]);
equal(xs, [2, 1, 2]);
const sparse = new Array<number>(4); sparse[1] = 2; sparse[3] = 2;
const seen: (number | undefined)[] = [];
equal(partitioned(sparse, n => { seen.push(n); return n === 2; }), [[2, 2], [undefined, undefined]]);
assert(seen.length === 4 && seen[0] === undefined && seen[2] === undefined);
const visits: number[] = [];
equal(folded(sparse, (acc, n) => { visits.push(n); return acc + n; }), 14);
equal(visits, [2, 2]);
assert(indexed(xs, -1) === undefined && indexed([], 0) === undefined);
assert(indexed(xs, 0) === 2);
// Object.groupBy requires a host with that API; absence is a real host error,
// not an invitation to install a hidden polyfill in the generated program.
if ('groupBy' in Object) {
    const keys: (number | undefined)[] = [];
    const groups = grouped(sparse, n => { keys.push(n); return n === undefined ? '__proto__' : 'two'; });
    assert(Object.getPrototypeOf(groups) === null);
    equal(groups['two'], [2, 2]);
    assert(groups['__proto__']?.length === 2 && keys.length === 4);
    equal(Object.keys(grouped([], () => 'empty')), []);
} else {
    let error: unknown;
    try { grouped([], () => 'empty'); } catch (cause) { error = cause; }
    assert(error instanceof TypeError);
}
