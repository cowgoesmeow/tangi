import assert from "node:assert/strict";
import { summarize } from "./performance-baseline";

// Linux reports the inherited affinity as an ordered list of ranges.
export function pairedCpus(allowed: string) {
  const cpus: number[] = [];
  for (const range of allowed.split(",")) {
    const [first, last = first] = range.split("-").map(Number);
    for (let cpu = first; cpu <= last && cpus.length < 2; cpu++) cpus.push(cpu);
    if (cpus.length === 2) break;
  }
  assert(cpus.length > 0, "missing Linux CPU affinity");
  return cpus.join(",");
}

// Number of observations per process pair. Never accept a missing workload.
const counts = {
  cold_build_ms: 5, check_25_ms: 4, runtime_250k_ms: 6,
  warm_edit_ms: 30, foreign_edit_ms: 5, hover_ms: 35, peak_rss_kib: 1,
  test_50_ms: 1, test_50_peak_rss_kib: 1,
};
export type Metric = keyof typeof counts;
export type Samples = Partial<Record<Metric, number[]>>;

export function compare(before: Samples, after: Samples, rounds: number) {
  return Object.entries(counts).map(([name, count]) => {
    const key = name as Metric;
    const n = count * rounds;
    const stats = (samples: Samples) => {
      const values = samples[key];
      assert(values?.length === n, `${key}: expected ${n} samples, got ${values?.length ?? 0}`);
      const { median, p95 } = summarize(values);
      return { p50: median, p95 };
    };
    const baseline = stats(before), current = stats(after);
    const failures: string[] = [];
    if (current.p50 > baseline.p50 * 1.2) failures.push("median increased by more than 20%");
    // Avoid treating a scheduling hiccup as a regression for sub-ms operations.
    // RSS has only six process samples and is covered by the median budget.
    if (!key.endsWith("_rss_kib") && n >= 20 && current.p95 > Math.max(baseline.p95 * 1.5, baseline.p95 + 1)) {
      failures.push("p95 increased by more than 50% and 1 ms");
    }
    return { key, n, baseline, current, failures };
  });
}
