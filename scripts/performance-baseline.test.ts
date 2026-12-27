import { expect, test } from "bun:test";
import { deadline, summarize } from "./performance-baseline";

test("a missing editor response identifies the stalled request", async () => {
  const pending = Promise.withResolvers<void>();
  await expect(deadline(pending.promise, "diagnostics v7", 1)).rejects.toThrow("diagnostics v7 exceeded");
  expect(await deadline(Promise.resolve(42), "hover")).toBe(42);
});

test("nearest-rank p95 retains slow diagnostic samples without mutating observations", () => {
  const samples = [100, ...Array.from({ length: 19 }, (_, i) => i + 1)];
  expect(summarize(samples)).toEqual({ samples, median: 10.5, p95: 19 });
  expect(samples[0]).toBe(100);
});

test("invalid or missing observations cannot produce a successful report", () => {
  for (const samples of [[], [NaN], [Infinity], [-1]]) expect(() => summarize(samples)).toThrow("invalid samples");
  expect(summarize([0, 0]).p95).toBe(0);
});
