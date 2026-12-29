// Standalone fixtures: no Tangi runtime imports. Oracles are idiomatic JavaScript.
import assert from 'node:assert/strict';

export const fixtures = [
  {
    name: 'checkout',
    source: `export fn checkout(price: number, quantity: number, member: boolean): string {
    let subtotal = price * quantity
    const shipping = if subtotal >= 100 { 0 } else { 8 }
    if member {
        subtotal = subtotal * 0.9
        \`Member total: \${subtotal + shipping}\`
    } else {
        const total = subtotal + shipping
        const label = "Total"
        \`\${label}: \${total}\`
    }
}
`,
    oracle: `export function checkout(price, quantity, member) {
  let subtotal = price * quantity;
  const shipping = subtotal >= 100 ? 0 : 8;
  if (member) { subtotal *= 0.9; return \`Member total: \${subtotal + shipping}\`; }
  const total = subtotal + shipping;
  const label = 'Total';
  return \`\${label}: \${total}\`;
}`,
    async check(api, oracle) {
      for (const args of [[20, 2, false], [50, 2, false], [20, 2, true], [50, 2, true], [0, 0, false]]) {
        assert.equal(api.checkout(...args), oracle.checkout(...args));
      }
    },
  },
  {
    name: 'routing',
    source: `fn add(a: number, b: number): number { a + b }
export fn route(source: () -> number): string {
    match source() { 0 -> "empty", 1 -> "one", _ -> "many" }
}
export fn pipeline(source: () -> number): number { source() |> add(_, 3) |> add(4, _) }
export fn classify(n: number): number {
    if n < 0 { if n < -4 { -2 } else { -1 } }
    else { if n > 4 { 2 } else { 1 } }
}
`,
    oracle: `export function route(source) { switch (source()) { case 0: return 'empty'; case 1: return 'one'; default: return 'many'; } }
export function pipeline(source) { return source() + 7; }
export function classify(n) { if (n < 0) return n < -4 ? -2 : -1; return n > 4 ? 2 : 1; }`,
    async check(api, oracle) {
      for (const n of [-10, -4, -1, 0, 1, 4, 9]) {
        for (const name of ['route', 'pipeline']) {
          const trace = [];
          assert.equal(api[name](() => { trace.push(n); return n; }), oracle[name](() => n));
          assert.deepEqual(trace, [n]);
          const error = new Error('source');
          assert.throws(() => api[name](() => { throw error; }), e => e === error);
        }
        assert.equal(api.classify(n), oracle.classify(n));
      }
    },
  },
  {
    name: 'validation',
    source: `fn positive(n: number): Result<number, string> { if n > 0 { Ok(n) } else { Err("positive") } }
export fn validate(a: number, b: number): Result<number, Array<string>> {
    collect {
        const left = positive(a)?
        const right = positive(b)?
        left + right
    }
}
`,
    oracle: `export function validate(a, b) {
  const errors = [];
  if (!(a > 0)) errors.push('positive');
  if (!(b > 0)) errors.push('positive');
  return errors.length ? { ok: false, error: errors } : { ok: true, value: a + b };
}`,
    async check(api, oracle) {
      for (const args of [[2, 3], [0, 3], [2, -1], [0, -1]]) assert.deepEqual(api.validate(...args), oracle.validate(...args));
    },
  },
  {
    name: 'async',
    source: `export async fn load(source: () -> Promise<Result<number, string>>): Result<number, string> {
    const n = (source() |> await)?
    Ok(n + 7)
}
`,
    oracle: `export async function load(source) { const result = await source(); if (!result.ok) return result; return { ok: true, value: result.value + 7 }; }`,
    async check(api, oracle) {
      for (const value of [{ ok: true, value: 3 }, { ok: false, error: 'stop' }]) {
        const trace = [];
        const pending = api.load(() => { trace.push('source'); return Promise.resolve(value); });
        trace.push('caller');
        assert.deepEqual(await pending, await oracle.load(() => Promise.resolve(value)));
        assert.deepEqual(trace, ['source', 'caller']);
        if (!value.ok) assert.strictEqual(await api.load(() => Promise.resolve(value)), value);
      }
      const error = new Error('load');
      await assert.rejects(api.load(() => Promise.reject(error)), e => e === error);
      await assert.rejects(api.load(() => { throw error; }), e => e === error);
    },
  },
  {
    name: 'helpers',
    source: `export fn select(xs: Array<number>): Array<number> {
    xs |> Array.filterMap((n: number) => if n % 2 == 0 { Some(n * 3) } else { None })
}
export fn fallback(value: Option<number>): number { value |> Option.unwrapOr(9) }
`,
    oracle: `export function select(xs) { return xs.filter(n => n % 2 === 0).map(n => n * 3); }
export function fallback(value) { return value === undefined ? 9 : value; }`,
    async check(api, oracle) {
      for (const xs of [[], [0], [-4, -3, 0, 1, 2]]) {
        const before = [...xs];
        assert.deepEqual(api.select(xs), oracle.select(xs));
        assert.deepEqual(xs, before);
      }
      for (const value of [undefined, 0, 3]) assert.equal(api.fallback(value), oracle.fallback(value));
    },
  },
];
