import { test, expect } from 'bun:test';
import { mkdtempSync, mkdirSync, writeFileSync, rmSync, symlinkSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { inputSnapshot, sameInputs, ownerRoot } from '../src/inputs';

test('linked closed inputs invalidate results, unrelated siblings do not', () => {
  const dir = mkdtempSync(join(tmpdir(), 'floe-inputs-'));
  try {
    for (const name of ['app', 'linked', 'other']) mkdirSync(join(dir, name));
    writeFileSync(join(dir, 'app/main.fl'), 'import { value } from "../linked/value.fl"');
    writeFileSync(join(dir, 'linked/value.fl'), 'let value = 1');
    const before = inputSnapshot(join(dir, 'app'));
    writeFileSync(join(dir, 'other/main.fl'), 'let unrelated = 2');
    expect(sameInputs(before, inputSnapshot(join(dir, 'app')))).toBe(true);
    writeFileSync(join(dir, 'linked/value.fl'), 'let value = 2');
    expect(sameInputs(before, inputSnapshot(join(dir, 'app')))).toBe(false);
    mkdirSync(join(dir, 'app/node_modules'));
    symlinkSync(join(dir, 'linked'), join(dir, 'app/node_modules/linked'), 'dir');
    writeFileSync(join(dir, 'app/main.fl'), 'import { value } from "linked"');
    writeFileSync(join(dir, 'linked/package.json'), '{"name":"linked","exports":"./value.fl"}');
    const linked = inputSnapshot(join(dir, 'app'));
    writeFileSync(join(dir, 'linked/value.fl'), 'let value = 3');
    expect(sameInputs(linked, inputSnapshot(join(dir, 'app')))).toBe(false);
    mkdirSync(join(dir, 'app/.floe'));
    const beforeBuild = inputSnapshot(join(dir, 'app'));
    writeFileSync(join(dir, 'app/.floe/main.js'), 'export const value = 3');
    expect(sameInputs(beforeBuild, inputSnapshot(join(dir, 'app')))).toBe(true);
  } finally { rmSync(dir, { recursive: true, force: true }); }
});
test('standalone projects and nested packages have distinct compiler owners', () => {
  const dir = mkdtempSync(join(tmpdir(), 'floe-owners-'));
  try {
    for (const name of ['one', 'two', 'one/nested']) mkdirSync(join(dir, name), { recursive: true });
    expect(ownerRoot(join(dir, 'one/main.fl'))).toBe(join(dir, 'one'));
    expect(ownerRoot(join(dir, 'two/main.fl'))).toBe(join(dir, 'two'));
    writeFileSync(join(dir, 'one/package.json'), '{}');
    writeFileSync(join(dir, 'one/nested/package.json'), '{}');
    expect(ownerRoot(join(dir, 'one/nested/main.fl'))).toBe(join(dir, 'one/nested'));
    expect(ownerRoot(join(dir, 'one/main.fl'))).toBe(join(dir, 'one'));
  } finally { rmSync(dir, { recursive: true, force: true }); }
});
