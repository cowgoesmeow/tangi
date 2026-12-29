import { nearestTest } from "./tasks";

export type TestBlock = { name: string; offset: number };
/** Use the same name decoding and duplicate-name rules as Test Nearest. */
export function testBlocks(source: string): TestBlock[] {
  const tokens = /\/\*|\/\/[^\n]*|"(?:\\[\s\S]|[^"\\])*"|`(?:\\[\s\S]|[^`\\])*`|[A-Za-z_][A-Za-z_0-9]*|[{}]/g;
  const result: TestBlock[] = [];
  let depth = 0;
  for (let token; (token = tokens.exec(source));) {
    if (token[0] === "/*") {
      let nesting = 1;
      while (nesting) {
        const open = source.indexOf("/*", tokens.lastIndex), close = source.indexOf("*/", tokens.lastIndex);
        if (close < 0) return result;
        if (open >= 0 && open < close) { nesting++; tokens.lastIndex = open + 2; }
        else { nesting--; tokens.lastIndex = close + 2; }
      }
    } else if (token[0] === "{") depth++;
    else if (token[0] === "}") depth--;
    else if (token[0] === "test" && depth === 0) {
      const name = nearestTest(source, token.index);
      if (name !== undefined) result.push({ name, offset: token.index });
    }
  }
  return result;
}

export function byteColumn(line: string, character: number): number {
  return Buffer.byteLength(line.slice(0, character), "utf8");
}
export function utf16Column(line: string, bytes: number): number {
  return Buffer.from(line).subarray(0, bytes).toString("utf8").length;
}
export type NavigationLocation = { path: string; row: number; column: number; text: string; name?: string };
export function navigationLocations(json: string): NavigationLocation[] {
  const values: unknown = JSON.parse(json);
  if (!Array.isArray(values) || !values.every(value => value && typeof value.path === "string" &&
    Number.isInteger(value.row) && value.row > 0 && Number.isInteger(value.column) && value.column >= 0 &&
    typeof value.text === "string" && value.column <= Buffer.byteLength(value.text) &&
    (value.name === undefined || typeof value.name === "string"))) throw new Error("Invalid Tangi navigation response");
  return values;
}
