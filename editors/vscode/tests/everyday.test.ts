import { expect, test } from "bun:test";
import { byteColumn, navigationLocations, testBlocks, utf16Column } from "../src/everyday-model";

test("Explorer and CodeLens identify only complete top-level tests at UTF-16 offsets", () => {
  const source = '// test "comment" {}\n/* outer /* nested */ test "comment" {} */\nconst text = "test \\"string\\" {}"\nfn helper() { test "nested" {} }\ntest "café \\u{1f680}" { const brace = "}"; assert true }\ntest "--help" { assert false }';
  expect(testBlocks(source)).toEqual([
    { name: "café 🚀", offset: source.indexOf('test "café') },
    { name: "--help", offset: source.indexOf('test "--help') },
  ]);
  expect(testBlocks('test "unfinished" { assert true')).toEqual([]);
});

test("Explorer refuses ambiguous exact names and names that cannot reach the CLI", () => {
  expect(() => testBlocks('test "same" {}\ntest "s\\u0061me" {}')).toThrow("Duplicate test name");
  expect(() => testBlocks('test "bad\\0name" {}')).toThrow("NUL");
  expect(testBlocks('test "a\\nquoted\\\" name" {}')[0].name).toBe('a\nquoted" name');
});

test("navigation translates VS Code UTF-16 positions to the CLI byte contract and back", () => {
  const line = "const café🚀 = value";
  const character = line.indexOf("value");
  const bytes = byteColumn(line, character);
  expect(bytes).toBe(character + 3);
  expect(utf16Column(line, bytes)).toBe(character);
  expect(byteColumn("", 0)).toBe(0);
});

test("navigation preserves CLI one-based rows and zero-based UTF-8 columns", () => {
  const location = { path: "/project/src/math.tg", row: 3, column: 8, text: "export fn twice", name: "twice" };
  expect(navigationLocations(JSON.stringify([location]))).toEqual([location]);
  expect(navigationLocations("[]")).toEqual([]);
});

test("malformed navigation output cannot become a bogus editor location", () => {
  const valid = { path: "/project/app.tsx", row: 1, column: 0, text: "value" };
  for (const patch of [{ row: 0 }, { row: 1.5 }, { column: -1 }, { column: 6 }, { text: null }, { path: null }, { name: 7 }])
    expect(() => navigationLocations(JSON.stringify([{ ...valid, ...patch }]))).toThrow("Invalid Tangi navigation response");
  expect(() => navigationLocations('{}')).toThrow("Invalid Tangi navigation response");
});
