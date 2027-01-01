(<T extends Record<string, { before: unknown; after: unknown }>>(first: T, second: T): T => {
  const equal = (left: unknown, right: unknown): boolean => {
    if (left === right) return true;
    if (left === null || right === null || typeof left !== 'object' || typeof right !== 'object') return false;
    if (Array.isArray(left) || Array.isArray(right)) {
      return Array.isArray(left) && Array.isArray(right) && left.length === right.length
        && left.every((value, index) => index in right && equal(value, right[index]))
        && right.every((_, index) => index in left);
    }
    if (left instanceof Map || right instanceof Map) {
      return left instanceof Map && right instanceof Map && left.size === right.size
        && Array.from(left).every(([key, value]) => right.has(key) && equal(value, right.get(key)));
    }
    if (left instanceof Set || right instanceof Set) {
      return left instanceof Set && right instanceof Set && left.size === right.size
        && Array.from(left).every(value => right.has(value));
    }
    const plain = (value: object) => Object.getPrototypeOf(value) === Object.prototype || Object.getPrototypeOf(value) === null;
    if (!plain(left) || !plain(right)) return false;
    const a = left as Record<string, unknown>;
    const b = right as Record<string, unknown>;
    return Array.from(new Set([...Object.keys(a), ...Object.keys(b)])).every(key => equal(a[key], b[key]));
  };
  const result = Object.assign(Object.create(null), first);
  for (const key of Object.keys(second)) {
    const before = Object.prototype.hasOwnProperty.call(first, key) ? first[key].before : second[key].before;
    const after = second[key].after;
    if (equal(before, after)) delete result[key];
    else result[key] = Object.assign({}, first[key], second[key], { before, after });
  }
  return result;
})($0, $1)
