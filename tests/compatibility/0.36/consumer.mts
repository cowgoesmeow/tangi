import { label, reading, split } from "./dist/index.js";

type Reading = { ok: true; value: number } | { ok: false; error: string };
const read: (value: number, offset: number) => Reading = reading;
const good = read(3, -1);
const bad = read(1, -2);
if (good.ok !== true || good.value !== 4 || bad.ok !== false || bad.error !== "negative") {
  throw new Error("Result layout or early return changed");
}
const show: (name: string | undefined) => string = label;
if (show("") !== "" || show(undefined) !== "unknown") throw new Error("Option sentinel changed");
const parts: string[] = split("A𝄞");
if (parts.join("|") !== "0:A|1:𝄞") throw new Error("code point mapping changed");
type RequireFalse<T extends false> = T;
type RejectString = RequireFalse<string extends Parameters<typeof reading>[0] ? true : false>;
import type { Offset, Sample } from "./dist/sample.js";
const sample: Sample = { value: 3, offset: -1 };
const offset: Offset = sample;
if (!reading(sample.value, offset.offset).ok) throw new Error("structural alias rejected");
// @ts-expect-error Private method receivers are not public declarations.
import type { Box } from "./dist/sample.js";
