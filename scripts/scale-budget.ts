import assert from "node:assert/strict";
export type Observations = Record<string, number[]>;
export interface Calibration { schema: 1; control: string; pairs: number; ratios: Record<string, number> }
const required = [
  "directory_first_ms", "directory_repeat_ms", "incremental_watch_ms", "open_documents_peak_kib",
  "dependency_churn_rss_kib", "dependency_churn_ms", "generated_bundle_bytes",
  ...["matching", "nested", "pipes", "partials", "collections", "records", "propagation", "strings"].map(name => `generated_${name}_ms`),
];
export function validate(samples: Observations, pairs: number, keys = required) {
  assert(Number.isSafeInteger(pairs) && pairs >= 6 && pairs % 2 === 0, "expected at least six even pairs");
  assert(keys.length > 0, "missing workloads");
  assert.deepEqual(Object.keys(samples).sort(), [...keys].sort(), "missing or unexpected workloads");
  for (const key of keys) assert(samples[key]?.length === pairs && samples[key].every(n => Number.isFinite(n) && n > 0), `${key}: missing or invalid samples`);
}
export function calibrate(control: string, before: Observations, after: Observations, pairs: number): Calibration {
  assert(control, "missing released control identity");
  validate(before, pairs); validate(after, pairs);
  return { schema: 1, control, pairs, ratios: Object.fromEntries(Object.keys(before).map(key => [key,
    Math.max(...before[key].map((n, i) => Math.max(n / after[key][i], after[key][i] / n)))])) };
}
export function decide(calibration: Calibration, before: Observations, after: Observations, pairs: number) {
  assert(calibration.schema === 1 && calibration.control, "invalid calibration");
  assert.deepEqual(Object.keys(calibration.ratios).sort(), [...required].sort(), "missing calibrated workloads");
  validate(before, pairs, Object.keys(calibration.ratios)); validate(after, pairs, Object.keys(calibration.ratios));
  assert(calibration.pairs >= 6 && calibration.pairs % 2 === 0, "invalid calibration pairs");
  return Object.entries(calibration.ratios).map(([key, limit]) => {
    assert(Number.isFinite(limit) && limit >= 1, `${key}: invalid calibrated ratio`);
    const ratios = before[key].map((n, i) => after[key][i] / n).sort((a, b) => a - b);
    const ratio = (ratios[pairs / 2 - 1] + ratios[pairs / 2]) / 2;
    return { key, ratio, limit, regression: ratio > limit };
  });
}
