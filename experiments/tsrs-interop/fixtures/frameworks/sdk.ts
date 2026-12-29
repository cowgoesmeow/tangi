import { createRootRoute, createRoute, createRouter, createMemoryHistory } from "@tanstack/react-router";
import { QueryClient, queryOptions } from "@tanstack/react-query";
import { FormApi } from "@tanstack/react-form";
import { createIsomorphicFn } from "@tanstack/react-start";
import * as v from "valibot";
import { z } from "zod";
import { Elysia, t } from "elysia";
import { Hono } from "hono";

// Concrete adapters deliberately project generic framework APIs into Tangi-friendly contracts.
export async function routerPath(id: string) {
  const root = createRootRoute();
  const item = createRoute({ getParentRoute: () => root, path: "/items/$id" });
  const router = createRouter({ routeTree: root.addChildren([item]), history: createMemoryHistory({ initialEntries: ["/"] }) });
  return router.buildLocation({ to: "/items/$id", params: { id } }).pathname;
}
export async function queryValue(id: number) {
  const client = new QueryClient();
  try { return await client.fetchQuery(queryOptions({ queryKey: ["item", id], queryFn: async () => ({ id, label: `item:${id}` }) })); }
  finally { client.clear(); }
}
export function formValue(name: string) {
  const form = new FormApi({ defaultValues: { name: "" } });
  const unmount = form.mount();
  try { form.setFieldValue("name", name); return form.state.values.name; }
  finally { unmount(); }
}
export function startValue(value: string) {
  return createIsomorphicFn().server((text: string) => `server:${text}`).client((text: string) => `client:${text}`)(value);
}
export function valibotValue(value: string) {
  return v.parse(v.pipe(v.string(), v.trim(), v.minLength(1)), value);
}
export function zodValue(value: number) {
  return z.number().int().positive().transform(n => n * 2).parse(value);
}
export async function elysiaValue(id: number) {
  const app = new Elysia().get("/items/:id", ({ params }) => ({ id: params.id, framework: "elysia" }), { params: t.Object({ id: t.Numeric() }) });
  const response = await app.handle(new Request(`http://localhost/items/${id}`));
  return { status: response.status, text: await response.text() };
}
export async function honoValue(name: string) {
  const app = new Hono().get("/hello/:name", c => c.text(`hello:${c.req.param("name")}`));
  return (await app.request(`/hello/${encodeURIComponent(name)}`)).text();
}
