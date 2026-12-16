// Import the declaration for the .fl specifier, not the unchecked emitted body.
import * as api from "./.floe/main.fl";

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
// @ts-expect-error Require the caller to await the streamed text.
const synchronous: string = api.ai("hello");
