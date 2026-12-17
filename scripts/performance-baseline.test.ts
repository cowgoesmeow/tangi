import { expect, test } from "bun:test";
import { summarize } from "./performance-baseline";

test("nearest-rank p95 retains slow diagnostic samples without mutating observations", () => {
  const samples = [100, ...Array.from({ length: 19 }, (_, i) => i + 1)];
  expect(summarize(samples)).toEqual({ samples, median: 10.5, p95: 19 });
  expect(samples[0]).toBe(100);
});

test("invalid or missing observations cannot produce a successful report", () => {
  for (const samples of [[], [NaN], [Infinity], [-1]]) expect(() => summarize(samples)).toThrow("invalid samples");
  expect(summarize([0, 0]).p95).toBe(0);
});
