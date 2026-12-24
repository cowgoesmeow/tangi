// Adapted from fast-string-truncated-width 3.0.3 (see LICENSE).
import { block, bounds, finish, point, start } from "./width.js";
import { ANSI_RE, CJKT_WIDE_RE, CONTROL_RE, EMOJI_RE, LATIN_RE, MODIFIER_RE, TAB_RE } from "./patterns.js";

export type TruncationOptions = { limit?: number; ellipsis?: string; ellipsisWidth?: number };
export type WidthOptions = {
  controlWidth?: number;
  tabWidth?: number;
  emojiWidth?: number;
  regularWidth?: number;
  wideWidth?: number;
};
export type Result = { width: number; index: number; truncated: boolean; ellipsed: boolean };

export default function measure(input: string, truncation: TruncationOptions = {}, widths: WidthOptions = {}): Result {
  const { limit = Infinity, ellipsis = "" } = truncation;
  const limits = bounds(limit, truncation.ellipsisWidth ?? (ellipsis ? measure(ellipsis, {}, widths).width : 0));
  const { controlWidth = 0, tabWidth = 8, emojiWidth = 2, regularWidth = 1, wideWidth = 2 } = widths;
  const patterns: [RegExp, number][] = [
    [LATIN_RE, regularWidth], [ANSI_RE, 0], [CONTROL_RE, controlWidth],
    [TAB_RE, tabWidth], [EMOJI_RE, emojiWidth], [CJKT_WIDE_RE, wideWidth],
  ];
  let cursor = start(input.length);
  let index = 0;
  let previous = 0;
  // Upstream charges each matched block before the unmatched run preceding it.
  // Preserve that order and the UTF-16 offsets consumed by String.slice.
  while (index < input.length && !cursor.truncated) {
    const match = patterns.find(([pattern]) => {
      pattern.lastIndex = index;
      return pattern.test(input);
    });
    if (!match && ++index < input.length) continue;
    const end = index;
    if (match) {
      const [pattern, unit] = match;
      const count = pattern === CJKT_WIDE_RE ? Array.from(input.slice(index, pattern.lastIndex)).length
        : pattern === EMOJI_RE ? 1 : pattern.lastIndex - index;
      cursor = block(cursor, limits, index, count, unit);
      if (cursor.truncated) break;
      index = pattern.lastIndex;
    }
    if (end > previous) {
      let offset = match ? index : previous;
      for (const char of input.slice(previous, end).replaceAll(MODIFIER_RE, "")) {
        cursor = point(cursor, limits, offset, char.codePointAt(0)!, regularWidth, wideWidth);
        if (cursor.truncated) break;
        offset += char.length;
      }
    }
    previous = index;
  }
  return finish(cursor, limits, input.length);
}
