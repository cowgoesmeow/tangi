import { test, expect } from "bun:test";
import { mkdtemp, mkdir, writeFile, rm } from "node:fs/promises";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { nearestTest, diagnostics, projectRoot, contains } from "../src/tasks";

test("nearest test ignores comments, nested blocks and string braces and decodes names exactly", () => {
  const source = '// test "fake" {}\nconst text = "test \\"fake\\" {}"\ntest "selected \\u{1F680}" {\n  const text = "}"\n  assert true\n}\ntest "selected sibling" { assert false }';
  expect(nearestTest(source, source.indexOf("assert true"))).toBe("selected 🚀");
  expect(nearestTest(source, source.indexOf("assert false"))).toBe("selected sibling");
  expect(nearestTest(source, source.indexOf("const text"))).toBeUndefined();
  expect(() => nearestTest('test "a\\0b" { assert true }', 20)).toThrow("NUL");
  expect(nearestTest('test "--help" { assert true }', 20)).toBe("--help");
});

test("nearest rejects either occurrence of a duplicated decoded name", () => {
  const source = 'test "same" { assert true }\ntest "s\\u0061me" { assert false }\ntest "other" { assert true }';
  for (const token of ["assert true", "assert false"]) {
    expect(() => nearestTest(source, source.indexOf(token))).toThrow("Duplicate test name");
  }
  expect(nearestTest(source, source.lastIndexOf("assert true"))).toBe("other");
});

test("nearest test skips nested block comments before and inside tests", () => {
  const source = '/* outer /* inner */ { test "fake" { */\ntest "selected" {\n  /* outer /* inner */ } */\n  assert false\n}\ntest "sibling" { assert false }';
  expect(nearestTest(source, source.indexOf("assert false"))).toBe("selected");
  expect(nearestTest(source, source.lastIndexOf("assert false"))).toBe("sibling");
  expect(nearestTest(source, source.indexOf('test "fake"'))).toBeUndefined();
  expect(nearestTest('/* outer /* inner */ test "fake" {}', 30)).toBeUndefined();
});

test("package task root wins over nested tsconfig and unrelated cwd", async () => {
  const root = await mkdtemp(join(tmpdir(), "tangi-tasks-"));
  try {
    await mkdir(join(root, "nested/src"), { recursive: true });
    await writeFile(join(root, "package.json"), "{}");
    await writeFile(join(root, "nested/tsconfig.json"), "{}");
    expect(await projectRoot(join(root, "nested/src/main.tg"))).toBe(root);
    expect(contains(root, join(root, "nested/src/main.tg"))).toBe(true);
    expect(contains(root, root + "-sibling/main.tg")).toBe(false);
    await rm(join(root, "package.json"));
    expect(await projectRoot(join(root, "nested/src/main.tg"))).toBe(join(root, "nested"));
  } finally { await rm(root, { recursive: true, force: true }); }
});

test("diagnostic records ignore human output and preserve file coordinates", () => {
  const entry = { type: "diagnostic", file: "src/main.tg", line: 2, column: 8, message: "wrong", severity: "Error" };
  expect(diagnostics(`FAIL example\n${JSON.stringify(entry)}\nError: failed\n`)).toEqual([entry]);
  expect(diagnostics('{"type":"diagnostic","file":"a","line":null}')).toEqual([]);
});
