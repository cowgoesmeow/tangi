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

import {
  makeAccountId, tree, boxedTree, select, localTree, combined, oneSelection, allSelection,
  type PublicAccountId, type PublicTree, type PublicSelection,
  type LocalTreeAlias, type Combined, type StatusAlias,
} from '@qualification/library';
import { type AccountAlias, type AccountNode, type Selection, type Envelope } from '@qualification/sdk';

const id: PublicAccountId = makeAccountId('account:42');
const upstreamId: AccountAlias = id;
const recursive: PublicTree = tree(upstreamId);
const upstreamTree: AccountNode = recursive;
const boxed: Envelope<AccountNode> = boxedTree(id);
const one: PublicSelection = { kind: 'one', id, enabled: true };
const all: Selection = { kind: 'all', limit: 3, enabled: true };
const local: LocalTreeAlias = localTree();
const privateNames: Combined = combined({ label: 'packed', count: 42 });
const statusAlias: StatusAlias = state;
if (upstreamTree.children[0]?.id !== id || boxed.value.id !== id || boxed.source !== 'sdk'
    || select(one) !== id || select(all) !== 'all:3'
    || select(oneSelection(id, true)) !== id || select(allSelection(5, true)) !== 'all:5'
    || select({ kind: 'all', limit: 0, enabled: false }) !== 'disabled'
    || local.value !== 'root' || local.children.length !== 0
    || privateNames.label !== 'packed' || privateNames.count !== 42
    || statusAlias.__tag !== 'Ready') throw Error('public declaration matrix');
let invalidBrandRejected = false;
try {
  makeAccountId('not-an-account');
} catch (error) {
  if (!(error instanceof Error) || error.message !== 'invalid account id') throw error;
  invalidBrandRejected = true;
}
if (!invalidBrandRejected) throw Error('brand validator accepted invalid input');
if (false) {
  // @ts-expect-error a plain string cannot acquire the nominal upstream brand
  tree('account:42');
  // @ts-expect-error aliases must preserve the branded input, not widen to string
  const unbranded: PublicAccountId = 'account:42';
  // @ts-expect-error recursive children retain their record type
  const brokenTree: PublicTree = { id, children: [{ id: 42, children: [] }] };
  // @ts-expect-error recursive local aliases retain child fields
  const brokenLocal: LocalTreeAlias = { value: 'root', children: [{ value: 42, children: [] }] };
  // @ts-expect-error the intersection applies to both union arms, not only 'all'
  select({ kind: 'one', id });
  // @ts-expect-error the other grouped union arm also requires enabled
  select({ kind: 'all', limit: 3 });
  // @ts-expect-error a discriminant must select its corresponding payload
  select({ kind: 'one', limit: 3, enabled: true });
  // @ts-expect-error private record dependencies cannot erase intersection members
  combined({ label: 'missing count' });
  // @ts-expect-error generic results cannot widen their concrete recursive value
  const wrongBox: Envelope<string> = boxedTree(id);
  // @ts-expect-error typed adapters must validate their own required payloads
  oneSelection('account:42', true);
  // @ts-expect-error typed adapter flags are never unchecked or widened
  allSelection(3, 'yes');
}
