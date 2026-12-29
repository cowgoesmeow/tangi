import * as api from "./.tangi/main.d.tg";
type Equal<A, B> = (<T>() => T extends A ? 1 : 2) extends (<T>() => T extends B ? 1 : 2) ? true : false;
type Assert<T extends true> = T;
type Result<T> = { ok: true; value: T } | { ok: false; error: Error };
type Contracts = [
  Assert<Equal<typeof api.validEvent, (title: string, date: string) => boolean>>,
  Assert<Equal<typeof api.label, (name: string, age: number) => string>>,
  Assert<Equal<typeof api.errorStatus, () => number>>,
  Assert<Equal<typeof api.greeting, (name: string, age: number) => Promise<string>>>,
  Assert<Equal<typeof api.forbidden, () => Promise<string>>>,
  Assert<Equal<typeof api.zodUser, (name: string, age: number) => Result<{ name: string; age: number }>>>,
  Assert<Equal<typeof api.arkUser, (name: string, age: number) => Result<{ name: string; age: number }>>>,
  Assert<Equal<typeof api.valibotEvent, (title: string) => (
    { ok: true; value: { title: string }; error?: undefined } |
    { ok: false; error: Error; value?: undefined }
  )>>,
];
// @ts-expect-error ISO dates must not widen to numeric timestamps
api.validEvent("Meeting", 0);
// @ts-expect-error declarations must retain the schema's numeric input
api.label("Ada", "37");
// @ts-expect-error declarations must retain the RPC adapter's string input
api.greeting(37, 37);
const parsed = api.valibotEvent("Meeting");
if (parsed.ok) {
  // @ts-expect-error parsed data must not lose the inferred field type
  const wrongTitle: number = parsed.value.title;
}
