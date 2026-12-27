import assert from "node:assert/strict";
export type Observations = Record<string, number[]>;
export interface Calibration { schema: 2; control: string; pairs: number; ratios: Record<string, number> }
const required = [
  "directory_first_ms", "directory_repeat_ms", "incremental_watch_ms", "open_documents_peak_kib", "open_documents_edit_ms",
  "dependency_churn_peak_kib", "dependency_churn_ms", "generated_bundle_bytes",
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
  return { schema: 2, control, pairs, ratios: Object.fromEntries(Object.keys(before).map(key => [key,
    // An outlier must never make this gate looser than the fast median budget.
    Math.min(1.2, Math.max(...before[key].map((n, i) => Math.max(n / after[key][i], after[key][i] / n))))])) };
}
export function parseCalibration(value: unknown): Calibration {
  assert(value && typeof value === "object", "invalid calibration");
  assert("schema" in value && value.schema === 2 && "control" in value && typeof value.control === "string" && value.control.length > 0, "invalid calibration");
  assert("pairs" in value && typeof value.pairs === "number" && Number.isSafeInteger(value.pairs) && value.pairs >= 6 && value.pairs % 2 === 0, "invalid calibration pairs");
  assert("ratios" in value && value.ratios && typeof value.ratios === "object" && !Array.isArray(value.ratios), "invalid calibration ratios");
  assert.deepEqual(Object.keys(value.ratios).sort(), [...required].sort(), "missing calibrated workloads");
  const ratios: Record<string, number> = {};
  for (const [key, ratio] of Object.entries(value.ratios)) {
    assert(typeof ratio === "number" && Number.isFinite(ratio) && ratio >= 1 && ratio <= 1.2, `${key}: invalid calibrated ratio`);
    ratios[key] = ratio;
  }
  return { schema: 2, control: value.control, pairs: value.pairs, ratios };
}
export function decide(calibration: Calibration, before: Observations, after: Observations, pairs: number) {
  parseCalibration(calibration);
  validate(before, pairs); validate(after, pairs);
  return Object.entries(calibration.ratios).map(([key, limit]) => {
    assert(Number.isFinite(limit) && limit >= 1, `${key}: invalid calibrated ratio`);
    const ratios = before[key].map((n, i) => after[key][i] / n).sort((a, b) => a - b);
    const ratio = (ratios[pairs / 2 - 1] + ratios[pairs / 2]) / 2;
    return { key, ratio, limit, regression: ratio > limit };
  });
}
