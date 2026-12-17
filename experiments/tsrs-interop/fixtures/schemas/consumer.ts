import * as api from "./.floe/main.d.fl";
type Equal<A, B> = (<T>() => T extends A ? 1 : 2) extends (<T>() => T extends B ? 1 : 2) ? true : false;
type Assert<T extends true> = T;
type Contracts = [
  Assert<Equal<typeof api.validEvent, (title: string, date: string) => boolean>>,
  Assert<Equal<typeof api.label, (name: string, age: number) => string>>,
  Assert<Equal<typeof api.errorStatus, () => number>>,
  Assert<Equal<typeof api.greeting, (name: string, age: number) => Promise<string>>>,
  Assert<Equal<typeof api.forbidden, () => Promise<string>>>,
];
// @ts-expect-error ISO dates must not widen to numeric timestamps
api.validEvent("Meeting", 0);
// @ts-expect-error declarations must retain the schema's numeric input
api.label("Ada", "37");
// @ts-expect-error declarations must retain the RPC adapter's string input
api.greeting(37, 37);
