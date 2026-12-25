import { expect, test } from "bun:test";
import { compare, pairedCpus, type Samples } from "./performance-budget";

test("paired CPU selection respects an inherited sparse or single-CPU allocation", () => {
  expect(pairedCpus("3,7-12")).toBe("3,7");
  expect(pairedCpus("12-15")).toBe("12,13");
  expect(pairedCpus("6")).toBe("6");
});

function samples(): Samples {
  const values = (n: number) => Array(n).fill(10);
  return {
    cold_build_ms: values(30), check_25_ms: values(24), runtime_250k_ms: values(36),
    warm_edit_ms: values(180), foreign_edit_ms: values(30), hover_ms: values(210), peak_rss_kib: values(6),
    test_50_ms: values(6), test_50_peak_rss_kib: values(6),
  };
}

test("median regressions fail above but not at 20%, including memory", () => {
  const after = samples();
  after.check_25_ms!.fill(12);
  after.peak_rss_kib!.fill(12.1);
  expect(compare(samples(), after, 6).filter(r => r.failures.length).map(r => r.key)).toEqual(["peak_rss_kib"]);
});

test("default test time and peak memory are mandatory independent budgets", () => {
  const after = samples();
  after.test_50_ms!.fill(12.1);
  after.test_50_peak_rss_kib!.fill(13);
  expect(compare(samples(), after, 6).filter(r => r.failures.length).map(r => r.key))
    .toEqual(["test_50_ms", "test_50_peak_rss_kib"]);
  delete after.test_50_peak_rss_kib;
  expect(() => compare(samples(), after, 6)).toThrow("test_50_peak_rss_kib");
});

test("p95 catches repeated spikes with a stable median, not a single outlier or sub-ms noise", () => {
  const before = samples(), after = samples();
  after.cold_build_ms!.fill(16, 28);
  after.foreign_edit_ms![0] = 100;
  before.hover_ms!.fill(0.1);
  after.hover_ms!.fill(0.1).fill(1, 180);
  expect(compare(before, after, 6).filter(r => r.failures.length).map(r => r.key)).toEqual(["cold_build_ms"]);
});

test("incomplete or invalid comparisons cannot pass", () => {
  const after = samples();
  after.warm_edit_ms!.pop();
  expect(() => compare(samples(), after, 6)).toThrow("warm_edit_ms");
  expect(() => compare({}, {}, 6)).toThrow("cold_build_ms");
  after.warm_edit_ms!.push(NaN);
  expect(() => compare(samples(), after, 6)).toThrow("invalid samples");
});
