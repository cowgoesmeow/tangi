import { z } from 'zod';
import { Hono } from 'hono';
import { useState } from 'react';
import { addDays, format } from 'date-fns';
import type { Kysely } from 'kysely';
import { pgTable, text, integer } from 'drizzle-orm/pg-core';
import { Effect } from 'effect';
import { generateText, streamText } from 'ai';
import { workspaceUser } from '@foreign/model';
export function identity<T>(value: T): T { return value; }
export const generic = identity({ name: 'Ada', count: 1 });
export function overloaded(value: string): string;
export function overloaded(value: number): number;
export function overloaded(value: string | number): string | number { return value; }
export const stringCall = overloaded('Ada');
export const numberCall = overloaded(1);
declare const input: unknown;
export const user = z.object({ name: z.string(), age: z.number(), profile: z.object({ nick: z.string().optional() }).optional() }).parse(input);
export const nested = user.profile?.nick;
export const app = new Hono<{ Variables: { requestId: string }; Bindings: { TOKEN: string } }>();
app.get('/', c => {
  const requestId: string = c.get('requestId');
  const token: string = c.env.TOKEN;
  return c.text(requestId + token);
});
export const state = useState<{ count: number }>({ count: 0 });
state[1](previous => ({ count: previous.count + 1 }));
export const stateCount = state[0].count;
export const date = addDays(new Date(), 2);
export const formatted = format(date, 'yyyy');
export const workspace = workspaceUser();
interface Database { person: { id: number; name: string; age: number | null } }
declare const db: Kysely<Database>;
export const selected = db.selectFrom('person').select(['id', 'name']).execute();
export type Selected = Awaited<typeof selected>[number];
export declare const row: Selected;
export const people = pgTable('people', { name: text('name').notNull(), age: integer('age') });
export declare const drizzleRow: typeof people.$inferSelect;
export const effect = Effect.map(Effect.succeed(1), value => value.toString());
export const effectValue = Effect.runSync(effect);
export const aiResult = generateText({ model: 'openai/gpt-4o-mini', prompt: 'hello' });
export const aiStream = streamText({ model: 'openai/gpt-4o-mini', prompt: 'hello' }).textStream;
export const aiText = aiResult.then(result => result.text);
// Escape evidence: these assignments are intentionally accepted by TypeScript.
declare const foreignAny: any;
export const anyEscape: number = foreignAny;
export const assertionEscape = ('not a number' as unknown) as number;
const mutable = { count: 1 };
const readonlyAlias: Readonly<typeof mutable> = mutable;
mutable.count = 2;
export const aliasEscape: number = readonlyAlias.count;
const strings: string[] = [];
const covariant: (string | number)[] = strings;
covariant.push(1);
export const varianceEscape: string = strings[0];
const absent: { value?: string } = {};
export const optionalEscape: string = absent.value!;
