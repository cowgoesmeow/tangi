import { classify, later } from '../native/index.cjs';

// napi-rs emits `tag: string`, not a discriminated union. Validate at the boundary.
export type Reply = { tag: 'success'; value: string } | { tag: 'failure'; value: string };
export function tagged(input: string): Reply {
  const reply = classify(input);
  if (reply.tag !== 'success' && reply.tag !== 'failure') {
    throw new TypeError(`Unexpected native tag: ${reply.tag}`);
  }
  return { tag: reply.tag, value: reply.value };
}
export async function settled(input: string): Promise<Reply> {
  try {
    return { tag: 'success', value: await later(input) };
  } catch (error) {
    return { tag: 'failure', value: error instanceof Error ? error.message : String(error) };
  }
}
