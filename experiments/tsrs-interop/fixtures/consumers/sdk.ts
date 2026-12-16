import { sql, type Selectable, type Generated } from "kysely";
import { getTableName } from "drizzle-orm";
import { pgTable, text, integer } from "drizzle-orm/pg-core";
import { createStore } from "zustand/vanilla";
import { createTextStreamResponse } from "ai";
import { Effect } from "effect";

type Person = Selectable<{ id: Generated<number>; name: string }>;
export function selected(id: Person["id"]) {
  const row: Person = { id, name: "Ada" };
  return { id: row.id, name: row.name, query: sql`select ${row.id}`.toOperationNode().kind };
}
const users = pgTable("people", { id: integer().notNull(), name: text().notNull() });
type User = typeof users.$inferSelect;
export function inserted(name: User["name"]) {
  const row: User = { id: 2, name };
  return { name: row.name, table: getTableName(users) };
}
const counter = createStore(() => ({ count: 0 }));
export function increment(by: number) {
  counter.setState(state => ({ count: state.count + by }));
  return counter.getState();
}
export function stream(prefix: string) {
  const stream = new ReadableStream<string>({ start(controller) {
    controller.enqueue(prefix);
    controller.enqueue("!");
    controller.close();
  }});
  return createTextStreamResponse({ stream }).text();
}
export function doubled(n: number) {
  return Effect.runSync(Effect.map(Effect.succeed(n), value => value * 2));
}
