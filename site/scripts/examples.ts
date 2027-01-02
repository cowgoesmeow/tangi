import assert from "node:assert/strict";
import { execFileSync, spawnSync } from "node:child_process";
import { globSync, mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { demos } from "../src/demos";
const { version } = JSON.parse(readFileSync(new URL("../package.json", import.meta.url), "utf8"));
const exampleVersion = process.env.TANGI_EXAMPLES_VERSION ?? version;
assert.equal(
  execFileSync("tangi", ["--version"], { encoding: "utf8" }).trim(),
  `tangi ${exampleVersion}`,
);
if (exampleVersion !== version)
  console.warn(`Compatibility run with ${exampleVersion}; release ${version} remains unverified`);
const start = readFileSync("src/content/docs/start.md", "utf8");
assert.ok(start.includes(`releases/tag/v${version}`), "Download link must match the site release");
assert.ok(start.includes(`mise use github:cowgoesmeow/tangi@${version}`));
assert.ok(start.includes(`Expect \`tangi ${version}\``));
const suite = mkdtempSync(join(tmpdir(), "tangi-comparisons-"));
const modules: string[] = [];
const typeRoots = [join(process.cwd(), "node_modules/@types")];
function build(cwd: string, file: string, source: string) {
  const run = (cmd: string, ...args: string[]) =>
    execFileSync(cmd, args, { cwd, encoding: "utf8" });
  writeFileSync(join(cwd, file), source);
  for (const command of ["fmt", "check", "build"]) run("tangi", command, file);
  return run;
}
function compare(
  source: string,
  file: string,
  typescript: string,
  main?: string,
  expected?: string,
  inputs: string[][] = [[]],
  adapters: Array<[string, string]> = [],
  dependencies: string[] = [],
) {
  const cwd = join(suite, String(modules.length));
  mkdirSync(cwd);
  const generated = "#tangi/" + file;
  const run = (cmd: string, ...args: string[]) =>
    execFileSync(cmd, args, { cwd, encoding: "utf8" });
  if (main) {
    run("tangi", "init");
    run("bun", "install", "--ignore-scripts");
    if (dependencies.length) run("bun", "add", "--exact", "--ignore-scripts", ...dependencies);
    typeRoots.push(join(cwd, "node_modules/@types"));
    writeFileSync(join(cwd, "src", file + ".tg"), source);
    for (const [name, code] of adapters) writeFileSync(join(cwd, "src", name), code);
    run("bun", "run", "build");
    modules.push(join(cwd, "dist", file + ".d.ts"));
  } else {
    build(cwd, file + ".tg", source);
    modules.push(join(cwd, ".tangi", file + ".ts"));
  }
  writeFileSync(join(cwd, file + ".ts"), typescript);
  modules.push(join(cwd, file + ".ts"));
  if (!main) return;
  assert.ok(main.includes(generated), file);
  for (const code of [main, main.replace(generated, "./" + file + ".ts")]) {
    const consumer = code === main ? "main-tangi.ts" : "main-typescript.ts";
    writeFileSync(join(cwd, consumer), code);
    modules.push(join(cwd, consumer));
    writeFileSync(join(cwd, "main.ts"), code);
    const output = inputs.map((args) => run("bun", "main.ts", ...args).trim()).join("\n");
    assert.equal(output, expected, file);
  }
}
assert.ok(demos.length);
let count = 0;
try {
  for (const demo of demos) {
    const main = `import { ${demo.name} } from "#tangi/${demo.file}"; console.log(${demo.call})`;
    compare(demo.source, demo.file, demo.typescript, main, String(demo.result));
  }
  const reference = readFileSync("src/agent-reference.md", "utf8");
  const settings = reference.match(/^```tg title="settings.tg"\n([\s\S]*?)^```/m)?.[1];
  assert.ok(settings);
  const settingsRun = build(mkdtempSync(join(suite, "settings-")), "settings.tg", settings);
  settingsRun(
    "bun",
    "--eval",
    `
    import { Settings, Alerts, AccountId, Days, merge } from "./.tangi/settings.ts";
    import assert from "node:assert/strict";
    assert.equal(Days(0).error.code, "minimum");
    const base = Settings({ id: AccountId(1), token: "old", alerts: Alerts(), note: "keep" });
    const draft = Settings({ ...base, id: AccountId(2), note: undefined, alerts: Alerts({ enabled: false }) });
    const latest = Settings({ ...base, token: "new", alerts: Alerts({ interval: Days(3).value }) });
    const saved = merge(base, draft, latest);
    const { note, ...withoutNote } = latest;
    assert.equal(note, "keep");
    assert.deepEqual(saved, withoutNote);
    assert.equal(Object.hasOwn(saved, "note"), false);
    assert.equal(merge(base, draft, saved), saved);
  `,
  );
  count++;
  for (const page of globSync("src/content/docs/**/*.md")) {
    const text = readFileSync(page, "utf8");
    if (/\/tutorials\/(roster|updates|dispatch)\.md$/.test(page)) {
      const cwd = mkdtempSync(join(suite, "board-"));
      const snippets = [...text.matchAll(/^```tg\n([\s\S]*?)^```/gm)];
      const dispatch = page.endsWith("/dispatch.md");
      if (dispatch) {
        const schema = text.match(/^```ts title="schema.ts"\n([\s\S]*?)^```/m)?.[1];
        assert.ok(schema);
        writeFileSync(join(cwd, "schema.ts"), schema);
      }
      const file = dispatch
        ? "dispatch.tg"
        : page.endsWith("/roster.md")
          ? "roster.tg"
          : "board.tg";
      const run = build(cwd, file, snippets.map(([, code]) => code).join("\n"));
      const caller = [...text.matchAll(/^```ts\n([\s\S]*?)^```/gm)]
        .map(([, code]) => code)
        .join("\n");
      assert.ok(caller);
      writeFileSync(join(cwd, "try.ts"), caller);
      run("bun", "try.ts");
      count += snippets.length;
    }
    if (page.endsWith("/tutorials/boundaries.md")) {
      const cwd = mkdtempSync(join(suite, "boundaries-"));
      const adapter = text.match(/^```ts title="boundary.ts"\n([\s\S]*?)^```/m)?.[1];
      assert.ok(adapter);
      writeFileSync(join(cwd, "boundary.ts"), adapter);
      const snippets = [...text.matchAll(/^```tangi title="([\w.-]+\.tg)"\n([\s\S]*?)^```/gm)];
      for (const [, file, source] of snippets) build(cwd, file, source);
      writeFileSync(
        join(cwd, "main.ts"),
        `
        import assert from "node:assert/strict";
        import { copies, readDocument, loadDocument } from "./.tangi/settings.ts";
        import { withCleanup } from "./.tangi/cleanup.ts";
        assert.deepEqual(copies("2"), { ok: true, value: 2 });
        assert.equal(copies("0").ok, false);
        assert.equal(copies("2 boxes").ok, false);
        assert.deepEqual(readDocument('{"copies":2}'), { ok: true, value: { copies: 2 } });
        for (const invalid of ["{", "null", '{"copies":0}', '{"copies":"2"}', '{"copies":1.5}']) {
          assert.deepEqual(readDocument(invalid), { ok: false, error: "Invalid settings" });
        }
        assert.deepEqual(await loadDocument("not a url"), { ok: false, error: "Could not load settings" });
        let cleaned = 0;
        assert.equal(withCleanup(() => "done", () => { cleaned++; }), "done");
        assert.throws(() => withCleanup(() => { throw "failure"; }, () => { cleaned++; }), /failure/);
        assert.equal(cleaned, 2);
      `,
      );
      execFileSync("bun", ["main.ts"], { cwd, stdio: "inherit" });
      count += snippets.length;
      continue;
    }
    if (page.endsWith("/language/dispatch.md")) {
      const cwd = mkdtempSync(join(suite, "dispatch-"));
      const snippets = [...text.matchAll(/^```tg\n([\s\S]*?)^```/gm)];
      const run = build(cwd, "dispatch.tg", snippets.map(([, code]) => code).join("\n"));
      const caller = text.match(/^```ts\n([\s\S]*?)^```/m)?.[1];
      assert.ok(caller);
      writeFileSync(join(cwd, "try.ts"), caller);
      run("tangi", "expand", "dispatch.tg", "--symbol", "Delivery");
      assert.match(run("bun", "try.ts"), /Three parcels, route 12, no address on the board/);
      count += snippets.length;
    }
    if (page.endsWith("/language/data.md")) {
      const cwd = mkdtempSync(join(suite, "cart-"));
      const snippets = [...text.matchAll(/^```tg\n([\s\S]*?)^```/gm)];
      const source = snippets.map(([, code]) => code).join("\n");
      const run = build(cwd, "cart.tg", source);
      run(
        "bun",
        "--eval",
        `
        import { ProductId, Quantity, Line, Receipt, packetSizes } from "./.tangi/cart.ts";
        import assert from "node:assert/strict";
        assert.equal(Quantity(0).ok, false);
        const line = Line({ id: ProductId(42), quantity: Quantity(3).value });
        const draft = Line({ ...line, id: ProductId(43), quantity: Quantity(4).value });
        const saved = Line.patch(line, { quantity: draft.quantity });
        assert.deepEqual(saved, { id: 42, quantity: 4, gift: false });
        assert.equal(Line.eq(saved, draft), false);
        assert.deepEqual(Receipt({ buyer: "a", copies: 0 }), { buyer: "a", recipient: "a", copies: 0 });
        assert.deepEqual(packetSizes([0, 3]), [0, 24]);
      `,
      );
      count += snippets.length;
    }
    if (page.includes("/correctness/") && !page.endsWith("/index.md")) {
      const cwd = mkdtempSync(join(suite, "correctness-"));
      const files = [...text.matchAll(/^```tg title="([\w.-]+\.tg)"\n([\s\S]*?)^```/gm)];
      assert.ok(
        files.some(([, name]) => name.endsWith(".test.tg")),
        page,
      );
      for (const [, name, code] of files) writeFileSync(join(cwd, name), code);
      execFileSync("tangi", ["check", "."], { cwd });
      execFileSync("tangi", ["test", "."], { cwd });
      count += files.length;
    }
    const pairs = [
      ...text.matchAll(
        /^```tangi title="([\w-]+)\.tg"\n([\s\S]*?)^```\s+```ts title="\1\.ts"\n([\s\S]*?)^```/gm,
      ),
    ];
    assert.equal(pairs.length, text.match(/^```tangi\b/gm)?.length ?? 0, page);
    for (const [index, pair] of pairs.entries()) {
      const [, file, source, ts] = pair;
      const section = text.slice(pair.index, pairs[index + 1]?.index);
      const main = section.match(/^```ts title="main.ts"\n([\s\S]*?)^```/m)?.[1];
      const expected = page.endsWith("/start.md")
        ? "2"
        : section.match(/^```text\n([\s\S]*?)^```/m)?.[1].trim();
      const inputs = [...section.matchAll(/^bun main\.ts(.*)$/gm)].map(([, args]) =>
        args.trim() ? args.trim().split(/\s+/) : [],
      );
      if (page.includes("/tutorials/") || page.endsWith("/start.md"))
        assert.ok(main && expected, page);
      const adapters = [...text.matchAll(/^```ts title="(boundary\.ts)"\n([\s\S]*?)^```/gm)].map(
        ([, name, code]): [string, string] => [name, code],
      );
      const dependencies = [...text.matchAll(/^bun add --exact ([\w@./-]+)$/gm)].map(
        ([, name]) => name,
      );
      compare(
        source,
        file,
        ts,
        main,
        expected,
        inputs.length ? inputs : [[]],
        adapters,
        dependencies,
      );
      count++;
    }
  }
  assert.ok(count, "No Tangi fences discovered");
  execFileSync(
    "bun",
    [
      "node_modules/typescript/bin/tsc",
      "--ignoreConfig",
      "--noEmit",
      "--strict",
      "--target",
      "esnext",
      "--module",
      "esnext",
      "--moduleDetection",
      "force",
      "--skipLibCheck",
      "--moduleResolution",
      "bundler",
      "--typeRoots",
      typeRoots.join(","),
      "--types",
      "node,bun",
      "--allowImportingTsExtensions",
      ...modules,
    ],
    { stdio: "inherit" },
  );
} finally {
  rmSync(suite, { recursive: true, force: true });
}
const diagnostics = mkdtempSync(join(tmpdir(), ".conditions-"));
try {
  const file = join(diagnostics, "condition.tg");
  const quoted = 'export fn selected(): number { if "true" { 1 } else { 2 } }\n';
  writeFileSync(file, quoted);
  const preview = execFileSync("tangi", ["check", file, "--fix", "--dry-run"], {
    encoding: "utf8",
  });
  assert.ok(preview.includes("Use boolean `true`"));
  assert.equal(readFileSync(file, "utf8"), quoted, "Preview must not change source");
  execFileSync("tangi", ["check", file, "--fix"]);
  const corrected = readFileSync(file, "utf8");
  assert.ok(corrected.includes("if true"));
  const run = build(diagnostics, "ice.tg", corrected);
  writeFileSync(
    join(diagnostics, "main.ts"),
    'import { selected } from "./.tangi/ice.ts"; console.log(selected());',
  );
  assert.equal(run("bun", "main.ts").trim(), "1");

  const numeric = "export fn selected(value: number): number { if value { 1 } else { 2 } }\n";
  writeFileSync(file, numeric);
  const rejected = spawnSync("tangi", ["check", file, "--fix", "--dry-run"], {
    encoding: "utf8",
  });
  assert.equal(rejected.status, 1);
  assert.ok(`${rejected.stdout}${rejected.stderr}`.includes("compare the number explicitly"));
  assert.equal(readFileSync(file, "utf8"), numeric, "Numeric conditions require a decision");
} finally {
  rmSync(diagnostics, { recursive: true, force: true });
}
console.log(
  `${count} guide examples, ${demos.length} homepage examples and condition fixes passed`,
);
