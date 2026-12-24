import original, * as before from "./original/dist/index.js";
import migrated, * as after from "fast-string-truncated-width";
import width from "fast-string-width";

// A narrower argument or wider result breaks at least one direction.
const candidate: typeof before = after;
const baseline: typeof after = before;
const inputs = [
  "", "plain text", "\t\n\x00", "\x1b[31mred\x1b[0m", "e\u0301", "\u3000\uff01", "\u231b\u2329",
  "\x1b]8;;https://example.org\x07link\x1b]8;;\x07", "東京カタカナ", "한글", "aΩbc", "\ud800", "\udc00",
  "\u{1f1ef}\u{1f1f5}", "\u{1f469}\u200d\u{1f4bb}", "\u{20000}字", "a".repeat(1001), "abc\t\u3000e\u0301\n",
];
let cases = 0;
for (const input of inputs) {
  for (const widths of [undefined, { tabWidth: 3, emojiWidth: 4, controlWidth: 1, wideWidth: 3 }, { regularWidth: 0 }]) {
    const options: before.WidthOptions | undefined = widths;
    const converted: after.WidthOptions | undefined = options;
    if (width(input, converted) !== original(input, {}, options).width) throw Error(`wrapper mismatch: ${input}`);
    for (const limit of [-1, 0, 1, 2, 4, 8, 999, 1000, Infinity]) {
      for (const ellipsis of [{}, { ellipsis: "…" }, { ellipsis: "...", ellipsisWidth: 2 }]) {
        const truncation: after.TruncationOptions = { limit, ...ellipsis };
        const legacy: before.TruncationOptions = truncation;
        const expected: after.Result = baseline.default(input, legacy, options);
        const actual: before.Result = candidate.default(input, truncation, converted);
        for (const key of ["width", "index", "truncated", "ellipsed"] as const) {
          if (!Object.is(actual[key], expected[key])) {
            throw Error(JSON.stringify({ input, truncation, widths, expected, actual }));
          }
        }
        cases++;
      }
    }
  }
}
if (migrated("plain text").width !== 10) throw Error("default options");
console.log(`${cases} result comparisons and ${inputs.length * 3} downstream calls passed`);
