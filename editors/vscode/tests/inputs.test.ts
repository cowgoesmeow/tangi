import { test, expect } from 'bun:test';
import { mkdtempSync, mkdirSync, writeFileSync, rmSync, symlinkSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { collectInputs, ownerRoot } from '../src/inputs';

test('closed linked inputs invalidate results, unrelated siblings do not', async () => {
  const dir = mkdtempSync(join(tmpdir(), 'floe-inputs-'));
  try {
    for (const name of ['app', 'linked', 'other']) mkdirSync(join(dir, name));
    writeFileSync(join(dir, 'app/main.fl'), 'import { value } from "../linked/value.fl"');
    writeFileSync(join(dir, 'linked/value.fl'), 'let value = 1');
    const before = await collectInputs(join(dir, 'app'));
    writeFileSync(join(dir, 'other/main.fl'), 'let unrelated = 2');
    expect(await before.current()).toBe(true);
    writeFileSync(join(dir, 'linked/value.fl'), 'let value = 2');
    expect(await before.current()).toBe(false);
    mkdirSync(join(dir, 'app/node_modules'));
    symlinkSync(join(dir, 'linked'), join(dir, 'app/node_modules/linked'), 'dir');
    writeFileSync(join(dir, 'app/main.fl'), 'import { value } from "linked"');
    writeFileSync(join(dir, 'linked/package.json'), '{"name":"linked","exports":"./value.fl"}');
    const linked = await collectInputs(join(dir, 'app'));
    writeFileSync(join(dir, 'linked/value.fl'), 'let value = 3');
    expect(await linked.current()).toBe(false);
  } finally { rmSync(dir, { recursive: true, force: true }); }
});
test('build output never invalidates its own task, including traversed imports and scaffold exports', async () => {
  const dir = mkdtempSync(join(tmpdir(), 'floe-outputs-'));
  try {
    mkdirSync(join(dir, 'app')); mkdirSync(join(dir, 'library'));
    writeFileSync(join(dir, 'app/package.json'), '{"floe":{"outDir":"generated"},"exports":{".":"./dist/index.js","types":"./dist/index.d.ts"}}');
    writeFileSync(join(dir, 'library/package.json'), '{"floe":{"outDir":"generated"}}');
    writeFileSync(join(dir, 'app/main.ts'), 'export { value } from "../library/generated/index"; export * from "./dist/index.js"');
    const inputs = await collectInputs(join(dir, 'app'));
    for (const name of ['app/dist', 'app/generated', 'library/generated']) {
      mkdirSync(join(dir, name));
      writeFileSync(join(dir, name, 'index.js'), 'export const value = 1');
      writeFileSync(join(dir, name, 'index.d.ts'), 'export declare const value: number');
    }
    expect(await inputs.current()).toBe(true);
    expect(inputs.affects(join(dir, 'app/generated/index.d.ts'))).toBe(false);
  } finally { rmSync(dir, { recursive: true, force: true }); }
});
test('extensionless declaration and index imports remain tracked outside the root', async () => {
  const dir = mkdtempSync(join(tmpdir(), 'floe-declarations-'));
  try {
    for (const name of ['app', 'shared', 'shared/declarations', 'shared/components']) mkdirSync(join(dir, name), { recursive: true });
    const dependencies = ['shared/types.d.ts', 'shared/declarations/index.d.ts', 'shared/components/index.tsx'];
    writeFileSync(join(dir, 'app/main.fl'), [
      'import { Value } from "../shared/types"',
      'import { Declaration } from "../shared/declarations"',
      'import { Component } from "../shared/components"',
    ].join('\n'));
    for (const name of dependencies) writeFileSync(join(dir, name), 'export type Value = number');
    for (const name of dependencies) {
      const inputs = await collectInputs(join(dir, 'app'));
      expect(inputs.has(join(dir, name))).toBe(true);
      writeFileSync(join(dir, name), 'export type Value = string');
      expect(await inputs.current()).toBe(false);
    }
    const inputs = await collectInputs(join(dir, 'app'));
    writeFileSync(join(dir, 'app/new.fl'), 'const added = 1');
    expect(await inputs.current()).toBe(false);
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
