import { test, expect } from 'bun:test';
import { spawnSync } from 'node:child_process';
import { join } from 'node:path';

test('editor clients retain independent roots and reject stale task results', () => {
  const result = spawnSync(process.execPath, [join(import.meta.dir, 'extension.fixture.ts')], { encoding: 'utf8' });
  expect(result.stderr).toBe('');
  expect(result.status).toBe(0);
});
