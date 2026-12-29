#!/usr/bin/env node
// Standalone design experiment, not a Tangi runtime or a proposed wire ABI.
import assert from 'node:assert/strict';
import { performance } from 'node:perf_hooks';
import vm from 'node:vm';

let checks = 0;
const check = (condition, message) => {
  assert.ok(condition, message);
  checks++;
};
const own = (value, key) => value !== null && typeof value === 'object'
  && Object.hasOwn(value, key);

function representation(kind) {
  let allocations = 0;
  const box = value => { allocations++; return value; };
  const sentinel = kind === 'symbol-global' ? Symbol.for('tangi.option.experiment.none.v1')
    : Symbol('none');
  const isBox = value => own(value, '$option') && value.$option === 'some';
  const none = kind.startsWith('symbol') ? sentinel
    : kind === 'tagged' ? Object.freeze({ $option: 'none' }) : undefined;
  const isNone = value => kind === 'tagged' ? own(value, '$option') && value.$option === 'none'
    : value === none;
  return {
    kind, none, isNone,
    some(value) {
      if (kind === 'tagged') return box({ $option: 'some', value });
      if (kind === 'selective' && (value === undefined || isBox(value))) {
        return box({ $option: 'some', value });
      }
      return value;
    },
    unwrap(value) {
      assert.ok(!isNone(value), `${kind}: unwrapping None`);
      return kind === 'tagged' || (kind === 'selective' && isBox(value))
        ? value.value : value;
    },
    allocations: () => allocations,
  };
}

// A type-directed ABI must carry evidence at generic calls. Unknown T uses the
// universal tagged ABI; concrete non-undefined payloads can use raw values.
function directed(payload) {
  const universal = representation('tagged');
  const raw = payload === 'number' || payload === 'nullable-number';
  return raw ? { ...representation('undefined'), kind: `directed<${payload}>` }
    : { ...universal, kind: `directed<${payload}>` };
}

const rows = [];
for (const kind of ['undefined', 'symbol-local', 'symbol-global', 'tagged', 'selective']) {
  const a = representation(kind);
  const b = representation(kind); // Independently instantiated package copies.
  const someNone = a.some(a.none);
  const nested = a.some(someNone);
  const preservesNested = !a.isNone(someNone) && !a.isNone(nested)
    && a.isNone(a.unwrap(someNone)) && !a.isNone(a.unwrap(nested));
  const genericUndefined = !a.isNone(a.some(undefined));
  const nullIsSome = !a.isNone(a.some(null)) && a.unwrap(a.some(null)) === null;
  check(nullIsSome, `${kind}: null must remain Some`);
  const crossPackage = b.isNone(a.none) && !b.isNone(someNone)
    && b.isNone(b.unwrap(someNone));
  const survives = clone => {
    try {
      const value = clone(someNone);
      return !a.isNone(value) && a.isNone(a.unwrap(value));
    } catch { return false; }
  };
  const json = survives(value => JSON.parse(JSON.stringify(value)));
  const clone = survives(value => structuredClone(value));
  rows.push({ kind, nested: preservesNested, genericUndefined, crossPackage, json, clone });
  check(preservesNested === (kind === 'tagged' || kind === 'selective'), `${kind}: nested result`);
  check(genericUndefined === (kind !== 'undefined'), `${kind}: generic undefined result`);
  check(crossPackage === (kind === 'tagged' || kind === 'selective'), `${kind}: package result`);
  check(json === (kind === 'tagged' || kind === 'selective'), `${kind}: JSON Some(None) result`);
  check(clone === (kind === 'tagged' || kind === 'selective'), `${kind}: clone result`);
}
console.log('Nested means distinguishing None / Some(None) / Some(Some(None)).');
console.table(rows);

// Realistic counterexamples, including cases a nested-only matrix misses.
const raw = representation('undefined');
check(raw.isNone(raw.some(raw.none)), 'raw identity collapses nested option');
const globalSymbol = representation('symbol-global');
check(globalSymbol.isNone(globalSymbol.some(globalSymbol.none)), 'global sentinel is a valid generic payload');
const localSymbol = representation('symbol-local');
check(!representation('symbol-local').isNone(localSymbol.none), 'duplicate package changes local symbol identity');
const foreignSymbol = vm.runInNewContext('Symbol.for("tangi.option.experiment.none.v1")');
check(globalSymbol.isNone(foreignSymbol), 'Symbol.for shares identity across VM contexts in one agent');
check(!representation('symbol-local').isNone(structuredClone(undefined)), 'local symbol None is not undefined');
assert.throws(() => structuredClone(globalSymbol.none), { name: 'DataCloneError' });
checks++;

const selective = representation('selective');
const tagged = representation('tagged');
let tagReads = 0;
const effectfulPayload = { get $option() { tagReads++; return 'customer-data'; } };
check(selective.some(effectfulPayload) === effectfulPayload, 'selective preserves ordinary payload identity');
check(tagReads === 1, 'selective structural tag probing invokes a user getter');
tagged.some(effectfulPayload);
check(tagReads === 1, 'tagged construction does not inspect payload');
const events = [];
const evaluate = value => { events.push(value); return value; };
tagged.some(evaluate('first'));
tagged.some(evaluate('second'));
assert.deepEqual(events, ['first', 'second']);
checks++;
console.log('Effect counterexample: selective structural probing reads a user getter; tag-shaped Proxy payloads can also trap inspection. A zero-effect constructor cannot assume arbitrary object inspection is pure.');
for (const a of [selective, tagged]) {
  let nested = a.none;
  for (let depth = 0; depth < 32; depth++) nested = a.some(nested);
  for (let depth = 0; depth < 32; depth++) {
    check(!a.isNone(nested), `${a.kind}: nested layer ${depth}`);
    nested = a.unwrap(nested);
  }
  check(a.isNone(nested), `${a.kind}: nested base`);
  // User objects resembling the ABI must be wrapped, not silently consumed.
  const user = { $option: 'some', value: 42, customer: true };
  check(a.unwrap(a.some(user)) === user, `${a.kind}: tag-shaped user data`);
  const genericIdentity = value => a.some(value);
  check(a.unwrap(genericIdentity(undefined)) === undefined, `${a.kind}: generic undefined payload`);
  const lost = JSON.parse(JSON.stringify(a.some(undefined)));
  // JSON drops undefined properties: neither scheme preserves presence without a codec.
  check(!Object.hasOwn(lost, 'value'), `${a.kind}: JSON loses explicit undefined payload property`);
  check(Object.hasOwn(structuredClone(a.some(undefined)), 'value'), `${a.kind}: clone preserves payload presence`);
}
const record = { present: undefined, nullable: null };
check(Object.hasOwn(record, 'present') && !Object.hasOwn(record, 'missing'), 'presence differs from undefined value');
check(!Object.hasOwn(JSON.parse(JSON.stringify(record)), 'present'), 'JSON loses record presence');
// Erased Settable<T>: undefined = Unchanged, null = Clear, otherwise Value(T).
// Its payload domain must exclude both sentinels, unlike Option's null-as-Some.
const unchanged = undefined;
const clear = null;
const classifySettable = operation => operation === undefined ? 'Unchanged'
  : operation === null ? 'Clear' : 'Value';
const settableValue = value => {
  if (value === undefined || value === null) {
    throw new TypeError('Erased Settable Value payload collides with Unchanged/Clear');
  }
  return value;
};
const applySettable = (current, operation) => operation === undefined ? current : operation;
check(classifySettable(unchanged) === 'Unchanged', 'erased Unchanged sentinel');
check(classifySettable(clear) === 'Clear', 'erased Clear sentinel');
check(classifySettable(settableValue(0)) === 'Value', 'falsy payload remains Value');
check(applySettable(7, unchanged) === 7, 'Unchanged preserves existing value');
check(applySettable(7, clear) === null, 'Clear removes existing value');
check(applySettable(7, settableValue(false)) === false, 'Value replaces existing value');
check(classifySettable(undefined) !== 'Value', 'unchecked Value(undefined) collides with Unchanged');
check(classifySettable(null) !== 'Value', 'unchecked Value(null) collides with Clear');
for (const ambiguous of [undefined, null]) {
  assert.throws(() => settableValue(ambiguous), {
    name: 'TypeError',
    message: 'Erased Settable Value payload collides with Unchanged/Clear',
  });
  checks++;
}
check(!tagged.isNone(tagged.some(null)) && classifySettable(null) === 'Clear',
  'Option null-as-Some is distinct from Settable Clear');
console.log('Erased Settable: undefined=Unchanged, null=Clear, other payloads=Value; Value(undefined/null) must be rejected because both collide with operation sentinels.');
console.log('Counterexamples: raw nesting collapses; local symbols fail duplicated packages; global symbols collide with generic payloads and cannot clone; JSON drops explicit undefined and record presence.');
console.log('Property presence and Settable require independent operations, not Option predicates.');

const number = directed('number');
const unknown = directed('unknown');
const nestedType = directed('Option<number>');
check(number.unwrap(number.some(7)) === 7, 'directed concrete number');
check(!unknown.isNone(unknown.some(undefined)), 'directed generic fallback');
check(!nestedType.isNone(nestedType.some(number.none)), 'directed nested fallback');
const genericMap = (source, target, option, fn) => source.isNone(option)
  ? target.none : target.some(fn(source.unwrap(option)));
const bridged = genericMap(number, unknown, number.some(7), value => value);
check(unknown.unwrap(bridged) === 7, 'concrete-to-generic bridge');
check(genericMap(number, unknown, number.none, value => value) === unknown.none, 'bridge preserves None');
check(number.unwrap(unknown.some(7)) !== 7, 'missing bridge corrupts raw consumer payload');
console.log('Type-directed: raw concrete payloads work only with proven domains; nested/unknown use tagged fallback and generic/package calls need explicit ABI bridges or dictionary evidence.');

// A schema-directed codec demonstrates a viable boundary, without claiming native
// JSON is lossless for arbitrary JS values. Unsupported payloads fail explicitly.
const option = inner => ({ option: inner });
function encode(schema, value, abi) {
  if (typeof schema === 'object') return abi.isNone(value) ? [0]
    : [1, encode(schema.option, abi.unwrap(value), abi)];
  if (schema === 'undefined') { assert.equal(value, undefined); return ['undefined']; }
  if (schema === 'nullable-number') {
    assert.ok(value === null || (typeof value === 'number' && Number.isFinite(value)));
    return value;
  }
  throw new Error('Unsupported payload schema');
}
function decode(schema, value, abi) {
  if (typeof schema === 'object') {
    assert.ok(Array.isArray(value));
    if (value.length === 1 && value[0] === 0) return abi.none;
    assert.ok(value.length === 2 && value[0] === 1);
    return abi.some(decode(schema.option, value[1], abi));
  }
  if (schema === 'undefined') { assert.deepEqual(value, ['undefined']); return undefined; }
  if (schema === 'nullable-number') {
    assert.ok(value === null || (typeof value === 'number' && Number.isFinite(value)));
    return value;
  }
  throw new Error('Unsupported payload schema');
}
for (const abi of [tagged, selective]) {
  for (const [schema, value] of [
    [option(option('nullable-number')), abi.some(abi.none)],
    [option(option('nullable-number')), abi.some(abi.some(null))],
    [option('undefined'), abi.some(undefined)],
  ]) {
    const encoded = encode(schema, value, abi);
    const decoded = decode(schema, JSON.parse(JSON.stringify(encoded)), abi);
    assert.deepEqual(encode(schema, decoded, abi), encoded);
    checks++;
  }
}
assert.throws(() => encode(option('nullable-number'), tagged.some(NaN), tagged));
assert.throws(() => decode(option('undefined'), [1, null], tagged));
checks += 2;
console.log('Serialization checkpoint: explicit versioned, schema-aware wire format; native JSON is not a general JS/Option codec.');

// Tiny fixed workloads, deliberately not a full benchmark. Allocation counts are
// constructor events, not heap bytes. Timings are descriptive, never pass/fail.
const count = 100_000;
let sink = 0;
function measure(abi, nested) {
  const before = abi.allocations();
  const start = performance.now();
  for (let i = 0; i < count; i++) {
    const value = nested ? abi.some(abi.some(i)) : abi.some(i);
    sink += nested ? abi.unwrap(abi.unwrap(value)) : abi.unwrap(value);
  }
  return { kind: abi.kind, workload: nested ? 'Some(Some(number))' : 'Some(number)',
    iterations: count, ms: +(performance.now() - start).toFixed(3),
    constructorAllocations: abi.allocations() - before };
}
const costs = [];
for (const kind of ['undefined', 'symbol-local', 'symbol-global', 'tagged', 'selective']) {
  const abi = representation(kind);
  measure(abi, false); // Warm this implementation before reporting.
  costs.push(measure(abi, false), measure(abi, true));
}
const concrete = directed('number');
costs.push(measure(concrete, false));
console.table(costs);
check(Number.isFinite(sink) && sink > 0, 'benchmark results consumed');
console.log(`PASS ${checks} checks. Costs exclude singleton None creation; JIT may scalar-replace constructor allocations; raw nested number speed does not establish semantic correctness.`);
console.log('RECOMMENDED CHECKPOINT: freeze semantics first (undefined-only None, null Some, independent presence/Settable). Use a universal tagged reference ABI for nested/generic correctness; assess selective escaping as an optimization with a versioned structural contract. Defer type-directed ABI until generic bridges, separate compilation and boundary codecs are specified. No runtime package dependency is required; any emitted helpers must share the same ABI.');
