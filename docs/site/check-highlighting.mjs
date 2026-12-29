// With the built site running, use the same Playwright project as the browser tests.
// TANGI_PLAYWRIGHT_PROJECT=/path/to/project node check-highlighting.mjs http://localhost:4321
import assert from 'node:assert/strict';
import { createRequire } from 'node:module';
import { resolve } from 'node:path';
import { palette } from '../highlight.mjs';

const project = process.env.TANGI_PLAYWRIGHT_PROJECT;
if (!project) throw new Error('Set TANGI_PLAYWRIGHT_PROJECT to the installed Playwright project');
const { chromium } = createRequire(resolve(project, 'package.json'))('@playwright/test');
const baseURL = new URL(process.argv[2]).origin;
const browser = await chromium.launch();
try {
  const page = await browser.newPage({ baseURL, colorScheme: 'dark' });
  async function check(selector, theme, roles) {
    const tokens = await page.locator(selector).evaluateAll(spans => spans.map(span => [span.textContent, getComputedStyle(span).color]));
    for (const [text, role] of Object.entries(roles)) {
      const colors = tokens.filter(([word]) => word === text).map(([, color]) => color);
      const rgb = palette[theme][role].slice(1).match(/../g).map(pair => parseInt(pair, 16));
      assert.deepEqual([...new Set(colors)], [`rgb(${rgb.join(', ')})`], `${page.url()} ${theme} ${selector} ${text}`);
    }
  }
  await page.goto('/docs/guide/pipes/');
  for (const theme of ['light', 'dark']) {
    await page.getByRole('combobox', { name: 'Select theme' }).selectOption(theme);
    await check('pre[data-language="tangi"] span', theme, { let: 'keyword', '|>': 'pipe', _: 'placeholder', number: 'type' });
    await check('p code span', theme, { '|>': 'pipe', _: 'placeholder' });
  }
  await page.goto('/docs/reference/syntax/');
  await check('pre[data-language="tangi,ignore"] span', 'dark', { let: 'keyword' });
  await page.goto('/');
  for (const theme of ['dark', 'light']) {
    if (await page.locator('html').getAttribute('data-theme') !== theme) await page.locator('#theme-toggle').click();
    await check('pre[data-language="tangi"] span', theme, { export: 'keyword', '|>': 'pipe', Ok: 'constructor' });
  }
  await page.goto('/playground/');
  const editor = page.locator('#editor-input .cm-content');
  await editor.click();
  await page.keyboard.press('ControlOrMeta+a');
  await page.keyboard.insertText('const n = if true { Some(1) } else { None } |> Option.unwrapOr(_, 0)');
  await check('#editor-input .cm-line span', 'dark', { if: 'keyword', else: 'keyword', '|>': 'pipe', _: 'placeholder', Some: 'constructor', Option: 'type' });
} finally {
  await browser.close();
}
