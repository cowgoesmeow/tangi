import './legacy.mjs';
import { reading } from '@example/readings';
import { assertNever, isTag, toNullable, type Variant } from '@example/readings/helpers';

type Lookup = { __tag: 'Found'; count: number } | { __tag: 'Missing' };
function count(value: Lookup): number | null {
  if (isTag(value, 'Found')) {
    const found: Variant<Lookup, 'Found'> = value;
    return found.count;
  }
  if (value.__tag === 'Missing') return null;
  return assertNever(value);
}

const result = reading(0, 0);
const zero: number | null = toNullable(result.ok ? result.value : undefined);
if (zero !== 0 || count({ __tag: 'Found', count: zero }) !== 0 || count({ __tag: 'Missing' }) !== null) {
  throw Error('Result or tagged union contract changed');
}
for (const value of [false, '', 0, null, undefined] as const) {
  if (toNullable(value) !== (value ?? null)) throw Error('null-only boundary changed');
}
