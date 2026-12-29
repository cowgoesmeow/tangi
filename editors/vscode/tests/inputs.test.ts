import { test, expect } from 'bun:test';
import { mkdtempSync, mkdirSync, writeFileSync, rmSync, symlinkSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { actionInputs, collectInputs, ownerRoot } from '../src/inputs';

test('directly requested files remain inputs even inside ignored trees', async () => {
  const dir = mkdtempSync(join(tmpdir(), 'tangi-direct-'));
  try {
    for (const name of ['dist', 'target', 'node_modules']) {
      mkdirSync(join(dir, name));
      const file = join(dir, name, 'main.tg');
      writeFileSync(file, 'const price = 3');
      const inputs = await actionInputs(dir, file, false);
      expect(inputs.affects(file)).toBe(true);
      writeFileSync(file, 'const price = 123');
      expect(await inputs.current()).toBe(false);
    }
  } finally { rmSync(dir, { recursive: true, force: true }); }
});

test('navigation includes sibling consumers only in a matching workspace', async () => {
  const dir = mkdtempSync(join(tmpdir(), 'tangi-siblings-'));
  try {
    const root = join(dir, 'packages/lib'), file = join(root, 'index.tg'), sibling = join(dir, 'app/index.tsx');
    mkdirSync(root, { recursive: true }); mkdirSync(join(dir, 'app'));
    writeFileSync(join(root, 'package.json'), '{}');
    writeFileSync(file, 'export const price = 3');
    writeFileSync(sibling, 'export const value = 2');
    for (const workspaces of [['packages/*'], { packages: ['packages/*'] }, ['packages/**/lib'], ['other/*']]) {
      writeFileSync(join(dir, 'package.json'), JSON.stringify({ workspaces }));
      const inputs = await actionInputs(root, file, true);
      const included = !Array.isArray(workspaces) || workspaces[0] !== 'other/*';
      expect(inputs.affects(sibling)).toBe(included);
      expect((await actionInputs(root, file, false)).affects(sibling)).toBe(false);
      writeFileSync(sibling, 'export const value = ' + JSON.stringify(workspaces));
      expect(await inputs.current()).toBe(!included);
    }
  } finally { rmSync(dir, { recursive: true, force: true }); }
});

test('module-specific TypeScript files invalidate mixed-language navigation', async () => {
  const dir = mkdtempSync(join(tmpdir(), 'tangi-navigation-'));
  try {
    for (const ext of ['mts', 'cts']) {
      const file = join(dir, 'consumer.' + ext);
      writeFileSync(file, 'export const price = 3');
      const before = await collectInputs(dir);
      expect(before.affects(file)).toBe(true);
      writeFileSync(file, 'export const price = 123');
      expect(await before.current()).toBe(false);
    }
  } finally { rmSync(dir, { recursive: true, force: true }); }
});

test('closed linked inputs invalidate results, unrelated siblings do not', async () => {
  const dir = mkdtempSync(join(tmpdir(), 'tangi-inputs-'));
  try {
    for (const name of ['app', 'linked', 'other']) mkdirSync(join(dir, name));
    writeFileSync(join(dir, 'app/main.tg'), 'import { value } from "../linked/value.tg"');
    writeFileSync(join(dir, 'linked/value.tg'), 'let value = 1');
    const before = await collectInputs(join(dir, 'app'));
    writeFileSync(join(dir, 'other/main.tg'), 'let unrelated = 2');
    expect(await before.current()).toBe(true);
    writeFileSync(join(dir, 'linked/value.tg'), 'let value = 2');
    expect(await before.current()).toBe(false);
    mkdirSync(join(dir, 'app/node_modules'));
    symlinkSync(join(dir, 'linked'), join(dir, 'app/node_modules/linked'), 'dir');
    writeFileSync(join(dir, 'app/main.tg'), 'import { value } from "linked"');
    writeFileSync(join(dir, 'linked/package.json'), '{"name":"linked","exports":"./value.tg"}');
    const linked = await collectInputs(join(dir, 'app'));
    writeFileSync(join(dir, 'linked/value.tg'), 'let value = 3');
    expect(await linked.current()).toBe(false);
  } finally { rmSync(dir, { recursive: true, force: true }); }
});
test('build output never invalidates its own task, including traversed imports and scaffold exports', async () => {
  const dir = mkdtempSync(join(tmpdir(), 'tangi-outputs-'));
  try {
    mkdirSync(join(dir, 'app')); mkdirSync(join(dir, 'library'));
    writeFileSync(join(dir, 'app/package.json'), '{"tangi":{"outDir":"generated"},"exports":{".":"./dist/index.js","types":"./dist/index.d.ts"}}');
    writeFileSync(join(dir, 'library/package.json'), '{"tangi":{"outDir":"generated"}}');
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
  const dir = mkdtempSync(join(tmpdir(), 'tangi-declarations-'));
  try {
    for (const name of ['app', 'shared', 'shared/declarations', 'shared/components']) mkdirSync(join(dir, name), { recursive: true });
    const dependencies = ['shared/types.d.ts', 'shared/declarations/index.d.ts', 'shared/components/index.tsx'];
    writeFileSync(join(dir, 'app/main.tg'), [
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
    writeFileSync(join(dir, 'app/new.tg'), 'const added = 1');
    expect(await inputs.current()).toBe(false);
  } finally { rmSync(dir, { recursive: true, force: true }); }
});
test('standalone projects and nested packages have distinct compiler owners', () => {
  const dir = mkdtempSync(join(tmpdir(), 'tangi-owners-'));
  try {
    for (const name of ['one', 'two', 'one/nested']) mkdirSync(join(dir, name), { recursive: true });
    expect(ownerRoot(join(dir, 'one/main.tg'))).toBe(join(dir, 'one'));
    expect(ownerRoot(join(dir, 'two/main.tg'))).toBe(join(dir, 'two'));
    writeFileSync(join(dir, 'one/package.json'), '{}');
    writeFileSync(join(dir, 'one/nested/package.json'), '{}');
    expect(ownerRoot(join(dir, 'one/nested/main.tg'))).toBe(join(dir, 'one/nested'));
    expect(ownerRoot(join(dir, 'one/main.tg'))).toBe(join(dir, 'one'));
  } finally { rmSync(dir, { recursive: true, force: true }); }
});

test('broken package links recover and retarget without edits to the old tree', async () => {
  const dir = mkdtempSync(join(tmpdir(), 'tangi-links-'));
  try {
    const root = join(dir, 'app');
    mkdirSync(join(root, 'node_modules'), { recursive: true });
    const link = join(root, 'node_modules/pkg');
    const main = join(root, 'main.tg');
    writeFileSync(main, 'export const x = 1');
    const overlays = new Map([[main, 'import { x } from "pkg"']]);
    symlinkSync(join(dir, 'one'), link, 'dir');
    const broken = await collectInputs(root, overlays);
    expect(await broken.current()).toBe(true);
    mkdirSync(join(dir, 'one'));
    writeFileSync(join(dir, 'one/provider.tg'), 'export const x = 2');
    expect(await broken.current()).toBe(false);
    const restored = await collectInputs(root, overlays);
    expect(restored.has(join(dir, 'one/provider.tg'))).toBe(true);
    rmSync(link);
    mkdirSync(join(dir, 'two'));
    symlinkSync(join(dir, 'two'), link, 'dir');
    expect(await restored.current()).toBe(false);
    const config = join(root, 'tangi.jsonc'), base = join(dir, 'base.jsonc');
    writeFileSync(config, '{ "extends": "../base.jsonc", }');
    const configured = await collectInputs(root);
    expect(configured.affects(config)).toBe(true);
    expect(configured.affects(base)).toBe(true);
    writeFileSync(base, '{}');
    expect(await configured.current()).toBe(false);
  } finally { rmSync(dir, { recursive: true, force: true }); }
});
