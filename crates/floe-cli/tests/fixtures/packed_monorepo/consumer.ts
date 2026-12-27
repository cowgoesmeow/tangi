import { greeting, next, currentStatus, type Status } from '@qualification/library';
import { decorate } from '@qualification/sdk';
const text: string = greeting('Ada');
const count: number = next(41);
const state: Status = currentStatus();
const compatible: { __tag: 'Ready'; value: string } | { __tag: 'Missing' } = state;
if (text !== decorate('Ada') || count !== 42 || compatible.__tag !== 'Ready' || compatible.value !== 'packed') throw Error('packed package ABI');
if (false) {
  // @ts-expect-error declarations retain the upstream parameter type
  greeting(42);
  // @ts-expect-error declarations retain the inferred upstream result
  const wrong: string = next(1);
  // @ts-expect-error generated union rejects invalid payloads
  const invalid: Status = { __tag: 'Ready', value: 42 };
}
