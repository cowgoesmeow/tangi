import * as api from "./.tangi/main.d.tg";
type Equal<A, B> = (<T>() => T extends A ? 1 : 2) extends (<T>() => T extends B ? 1 : 2) ? true : false;
type Assert<T extends true> = T;
type Contracts = [
  Assert<Equal<typeof api.router, (id: string) => Promise<string>>>,
  Assert<Equal<typeof api.query, (id: number) => Promise<string>>>,
  Assert<Equal<typeof api.form, (name: string) => string>>,
  Assert<Equal<typeof api.start, (value: string) => string>>,
  Assert<Equal<typeof api.valibot, (value: string) => string>>,
  Assert<Equal<typeof api.zod, (value: number) => number>>,
  Assert<Equal<typeof api.userLabel, (label: string, age: number) => string>>,
  Assert<Equal<typeof api.email, (input: string) => string>>,
  Assert<Equal<typeof api.validLabel, (input: string) => boolean>>,
  Assert<Equal<typeof api.elysia, (id: number) => Promise<string>>>,
  Assert<Equal<typeof api.hono, (name: string) => Promise<string>>>,
  Assert<Equal<typeof api.bun, (value: string) => number>>
];

// @ts-expect-error Router parameters remain strings.
api.router(42);
// @ts-expect-error Query identifiers remain numbers.
api.query("7");
// @ts-expect-error Form values remain strings.
api.form(1);
// @ts-expect-error Isomorphic values remain strings.
api.start(1);
// @ts-expect-error Valibot input remains text.
api.valibot(1);
// @ts-expect-error Zod input remains numeric.
api.zod("21");
// @ts-expect-error Schema projection preserves the age argument.
api.userLabel("Ada", "37");
// @ts-expect-error Email validation accepts text.
api.email(1);
// @ts-expect-error Safe parse wrappers accept text.
api.validLabel(1);
// @ts-expect-error Elysia identifiers remain numeric.
api.elysia("7");
// @ts-expect-error Hono names remain strings.
api.hono(1);
// @ts-expect-error Bun string width accepts text.
api.bun(1);
// @ts-expect-error Async adapters require awaiting their result.
const synchronous: string = api.query(7);
