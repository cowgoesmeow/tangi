// Run with the disposable output directory of verify-react.ts and agent-browser on PATH.
import assert from "node:assert/strict";
import { readFileSync, rmSync, writeFileSync } from "node:fs";
import { resolve } from "node:path";
import { $ } from "bun";

const root = resolve(process.argv[2]);
const session = `floe-refresh-${process.pid}`;
const browser = (...args: string[]) => $`agent-browser --session ${session} ${args}`.quiet().text();
const wait = async (text: string) => {
  try {
    await browser("wait", "--text", text);
  } catch (error) {
    throw new Error(`Expected ${text}; got ${await browser("snapshot", "-i")}`, { cause: error });
  }
};
const click = () => browser("click", "button[type=button]");
const origin = () => browser("eval", "performance.timeOrigin");

for (const name of ["react", "tanstack"]) {
  const app = resolve(root, `new ${name}`);
  process.chdir(app);
  const counter = "src/FloeCounter.fl";
  const source = readFileSync(counter, "utf8");
  const helper = "src/refreshStep.fl";
  const { createServer } = await import(Bun.resolveSync("vite", app));
  const server = await createServer({ server: { host: "127.0.0.1", port: 0 } });
  writeFileSync(helper, "export let step() -> number = { 2 }\n", { flag: "wx" });
  try {
    await server.listen();
    const url = server.resolvedUrls.local[0];
    if (name === "tanstack") assert.match(await (await fetch(url)).text(), /Floe count: 0/);
    await browser("open", url);
    await wait("Floe count: 0");
    // Start can serve the button before React attaches the click handler.
    await browser("wait", "--fn", `Object.keys(document.querySelector('button[type=button]') ?? {}).some(k => k.startsWith('__reactProps$'))`);
    const document = await origin();
    for (let i = 0; i < 5; i++) await click();
    await wait("Floe count: 5");
    const edited = 'import { step } from "./refreshStep"\n' + source
      .replace("count + 1", "count + step()")
      .replace("${props.label}:", "${props.label} step ${step()}:");
    writeFileSync(counter, edited);
    await wait("step 2: 5");
    await click();
    await wait("step 2: 7");
    writeFileSync(helper, "export let step() -> number = { 3 }\n");
    await wait("step 3: 7");
    const hooks = edited.replace("    <button", "    let (extra, setExtra) = useState<number>(1)\n    <button")
      .replace("count + step()", "count + step() + extra");
    writeFileSync(counter, hooks);
    await wait("step 3: 0");
    writeFileSync(counter, hooks.replace("+ extra", "+ missingValue"));
    await browser("wait", "vite-error-overlay");
    writeFileSync(counter, hooks.replace("step ${step()}", "fixed"));
    await wait("fixed: 0");
    await click();
    await wait("fixed: 4");
    assert.equal(await origin(), document, "document reloaded");
    console.log(`PASS ${name}: refresh, dependency, hook reset and recovery`);
  } finally {
    await server.close();
    writeFileSync(counter, source);
    rmSync(helper);
    await browser("close");
  }
}
