export function decorate(value: string): string { return `sdk:${value}`; }
export function increment(value: number): number { return value + 1; }

export type AccountId = string & { readonly __brand: 'AccountId' };
export type AccountAlias = AccountId;
export interface AccountNode {
  id: AccountAlias;
  children: AccountNode[];
}
export type Selection = ({ kind: 'one'; id: AccountId } | { kind: 'all'; limit: number }) & { enabled: boolean };
export type Envelope<T> = { value: T; source: 'sdk' };
function isAccountId(value: string): value is AccountId { return value.startsWith('account:'); }
export function accountId(value: string): AccountId {
  if (!isAccountId(value)) throw Error('invalid account id');
  return value;
}
export function accountTree(id: AccountAlias): AccountNode {
  return { id, children: [{ id, children: [] }] };
}
export function selectAccount(value: Selection): string {
  return value.enabled ? (value.kind === 'one' ? value.id : `all:${value.limit}`) : 'disabled';
}
export function envelope<T>(value: T): Envelope<T> { return { value, source: 'sdk' }; }
export function oneSelection(id: AccountId, enabled: boolean): Selection {
  return { kind: 'one', id, enabled };
}
export function allSelection(limit: number, enabled: boolean): Selection {
  return { kind: 'all', limit, enabled };
}
