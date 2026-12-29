// Run with the disposable output directory of verify-react.ts and agent-browser on PATH.
import assert from "node:assert/strict";
import { readFileSync, writeFileSync } from "node:fs";
import { resolve } from "node:path";
import { $ } from "bun";

const root = resolve(process.argv[2]);
const session = `tangi-refresh-${process.pid}`;
const browser = (...args: string[]) => $`agent-browser --session ${session} ${args}`.quiet().text();
const wait = async (text: string) => {
  try {
    await browser("wait", "--text", text);
  } catch (error) {
    throw new Error(`Expected ${text}; got ${await browser("snapshot", "-i")}`, { cause: error });
  }
};
const click = (text: string) => browser("find", "role", "button", "click", "--name", text, "--exact");
const origin = () => browser("eval", "performance.timeOrigin");

for (const name of ["new react", "new tanstack", "existing-react", "existing-tanstack"]) {
  const app = resolve(root, name);
  process.chdir(app);
  const component = "src/TangiReview.tsx";
  const domain = "src/review.tg";
  const source = readFileSync(component, "utf8");
  const logic = readFileSync(domain, "utf8");
  const { createServer } = await import(Bun.resolveSync("vite", app));
  const server = await createServer({ server: { host: "127.0.0.1", port: 0 } });
  try {
    await server.listen();
    const url = server.resolvedUrls.local[0];
    if (name.includes("tanstack")) assert.match(await (await fetch(url)).text(), /Publish with Tangi/);
    await browser("open", url);
    await wait("Remaining: Review the content");
    // Start can serve markup before React attaches the handlers.
    await browser("wait", "--fn", `Object.keys(document.querySelector('input[type=checkbox]') ?? {}).some(k => k.startsWith('__reactProps$'))`);
    const document = await origin();
    assert.equal((await browser("eval", `Array.from(document.querySelectorAll('button')).find(button => button.textContent === 'Submit for review').disabled`)).trim(), "true");
    await browser("find", "role", "checkbox", "check", "--name", "Content reviewed");
    await wait("Ready to submit");
    await click("Submit for review");
    await wait("In review");
    const edited = source.replace("<h2>{title}</h2>", "<h2>{title} — live edit</h2>");
    writeFileSync(component, edited);
    await wait("live edit");
    await wait("In review");
    await click("Publish");
    await wait("Published");
    writeFileSync(domain, logic.replace('Published -> "Published"', 'Published -> "Released"'));
    await wait("Released");
    const hooks = edited.replace("  const [state, setState]", "  useState(0)\n  const [state, setState]");
    writeFileSync(component, hooks);
    await wait("Remaining: Review the content");
    writeFileSync(domain, logic.replace('Draft -> "Draft"', 'Draft -> missingValue'));
    await browser("wait", "vite-error-overlay");
    writeFileSync(domain, logic);
    // The old component stays mounted behind the error overlay during recovery.
    await browser("wait", "--fn", "!document.querySelector('vite-error-overlay')");
    await wait("Remaining: Review the content");
    await browser("find", "role", "checkbox", "check", "--name", "Content reviewed");
    await click("Submit for review");
    await click("Publish");
    await wait("Published");
    await click("Reset draft");
    await wait("Remaining: Review the content");
    assert.equal(await origin(), document, "document reloaded");
    console.log(`PASS ${name}: workflow, refresh, domain dependency, hook reset and recovery`);
  } finally {
    await server.close();
    writeFileSync(component, source);
    writeFileSync(domain, logic);
    await browser("close");
  }
}
