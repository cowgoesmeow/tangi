import { describe, expect, test } from "bun:test";
import { calibrate, decide, parseCalibration, type Observations } from "./scale-budget";
const observations = (value: number): Observations => Object.fromEntries([
  "directory_first_ms", "directory_repeat_ms", "incremental_watch_ms", "open_documents_peak_kib", "open_documents_edit_ms",
  "dependency_churn_peak_kib", "dependency_churn_ms", "generated_bundle_bytes",
  ...["matching", "nested", "pipes", "partials", "collections", "records", "propagation", "strings"].map(name => `generated_${name}_ms`),
].map(key => [key, Array(6).fill(value)]));
describe("paired scale qualification", () => {
  test("rejects falsy, malformed and stale calibration reports before measurement", () => {
    for (const invalid of [null, false, 0, "", [], {}, { schema: 3, control: "released", pairs: 6, ratios: null }]) {
      expect(() => parseCalibration(invalid)).toThrow();
    }
    const valid = calibrate("released", observations(10), observations(11), 6);
    expect(parseCalibration(JSON.parse(JSON.stringify(valid)))).toEqual(valid);
    expect(() => parseCalibration({ ...valid, schema: 1 })).toThrow();
    expect(() => parseCalibration({ ...valid, schema: 2 })).toThrow();
    const stale = { ...valid, ratios: { ...valid.ratios } };
    delete stale.ratios.open_documents_edit_ms;
    expect(() => parseCalibration(stale)).toThrow();
    expect(() => parseCalibration({ ...valid, pairs: 6.5 })).toThrow();
  });
  test("rejects missing workloads and missing, nonfinite or nonpositive samples", () => {
    for (const bad of [[], [10], [10, 10, 10, 10, 10, NaN], [10, 10, 10, 10, 10, Infinity], [10, 10, 10, 10, 10, 0]]) {
      expect(() => calibrate("released", observations(10), { ...observations(10), directory_repeat_ms: bad }, 6)).toThrow();
    }
    const missing = observations(10); delete missing.generated_strings_ms;
    expect(() => calibrate("released", missing, missing, 6)).toThrow();
    expect(() => calibrate("released", observations(10), observations(10), 5)).toThrow();
  });
  test("uses observed variation without allowing a noisy control to hide a large regression", () => {
    const calibration = calibrate("released", observations(10), observations(12), 6);
    expect(decide(calibration, observations(10), observations(12), 6).every(row => !row.regression)).toBe(true);
    expect(decide(calibration, observations(10), observations(13), 6).every(row => row.regression)).toBe(true);
    const noisier = calibrate("released", observations(10), observations(15), 6);
    expect(decide(noisier, observations(10), observations(13), 6).every(row => row.regression)).toBe(true);
    const quieter = calibrate("released", observations(10), observations(11), 6);
    expect(decide(quieter, observations(10), observations(12), 6).every(row => row.regression)).toBe(true);
    noisier.ratios.generated_matching_ms = 17;
    expect(() => parseCalibration(noisier)).toThrow();
  });
  test("uses paired median and rejects corrupt calibration", () => {
    const calibration = calibrate("released", observations(10), observations(11), 6);
    const current = observations(10); current.incremental_watch_ms[0] = 100;
    expect(decide(calibration, observations(10), current, 6).some(row => row.regression)).toBe(false);
    calibration.ratios.incremental_watch_ms = NaN;
    expect(() => decide(calibration, observations(10), current, 6)).toThrow();
  });
});
