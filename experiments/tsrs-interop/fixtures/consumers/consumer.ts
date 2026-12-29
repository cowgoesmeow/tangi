// Explicitly select the emitted declaration, never the sibling implementation.
import * as api from "./.tangi/main.d.tg";

type Expected = {
  kysely: (id: number) => string;
  drizzle: (name: string) => string;
  zustand: (step: number) => number;
  ai: (text: string) => Promise<string>;
  effect: (value: number) => number;
};

type Equal<A, B> = (<T>() => T extends A ? 1 : 2) extends
  (<T>() => T extends B ? 1 : 2) ? true : false;
type Assert<T extends true> = T;
export type Checked = Assert<Equal<{ [K in keyof Expected]: typeof api[K] }, Expected>>;

// @ts-expect-error A numeric string is not a row ID.
api.kysely("7");
// @ts-expect-error Inserted names remain strings.
api.drizzle(7);
// @ts-expect-error Store increments remain numeric.
api.zustand("1");
// @ts-expect-error Stream input remains text.
api.ai(1);
// @ts-expect-error Effect input remains numeric.
api.effect("21");
// @ts-expect-error Require the caller to await the streamed text.
const synchronous: string = api.ai("hello");
