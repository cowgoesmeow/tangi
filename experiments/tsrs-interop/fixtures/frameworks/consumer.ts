import * as api from "./.floe/main.d.fl";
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
  Assert<Equal<typeof api.elysia, (id: number) => Promise<string>>>,
  Assert<Equal<typeof api.hono, (name: string) => Promise<string>>>,
  Assert<Equal<typeof api.bun, (value: string) => number>>
];
