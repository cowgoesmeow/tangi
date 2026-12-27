// Linux release LSP edit-burst benchmark. Usage: bun tests/lsp/bench_edits.ts /path/to/floe
import { mkdtemp, writeFile, rm, readFile } from "node:fs/promises";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { pathToFileURL } from "node:url";

interface Message {
  id?: number;
  method?: string;
  params?: { uri?: string; version?: number; diagnostics?: { severity: number; message: string }[] };
}
function parseMessage(text: string): Message {
  const value: unknown = JSON.parse(text);
  if (!value || typeof value !== "object") throw new Error("Invalid JSON-RPC message");
  const result: Message = {};
  if ("id" in value && typeof value.id === "number") result.id = value.id;
  if ("method" in value && typeof value.method === "string") result.method = value.method;
  if ("params" in value && value.params && typeof value.params === "object") {
    result.params = {};
    if ("uri" in value.params && typeof value.params.uri === "string") result.params.uri = value.params.uri;
    if ("version" in value.params && typeof value.params.version === "number") result.params.version = value.params.version;
    if ("diagnostics" in value.params && Array.isArray(value.params.diagnostics)) {
      result.params.diagnostics = value.params.diagnostics.map((diagnostic: unknown) => {
        if (!diagnostic || typeof diagnostic !== "object" || !("severity" in diagnostic) || typeof diagnostic.severity !== "number") throw new Error("Invalid diagnostic");
        if (!("message" in diagnostic) || typeof diagnostic.message !== "string") throw new Error("Missing diagnostic message");
        return { severity: diagnostic.severity, message: diagnostic.message };
      });
    }
  }
  return result;
}
function validateDiagnostics(diagnostic: Message, incompatible = false) {
  const errors = diagnostic.params?.diagnostics?.filter(d => d.severity === 1) ?? [];
  if (incompatible ? errors.length !== 1 || !/expected `number`.*found `string`|Type 'string' is not assignable to type 'number'/s.test(errors[0].message) : errors.length !== 0) {
    throw new Error(`Dependency diagnostics did not reflect the current TypeScript signature: ${JSON.stringify(errors)}`);
  }
}
const binary = process.argv[2];
if (!binary) throw new Error("Pass the release floe binary path");
const root = await mkdtemp(join(tmpdir(), "floe-lsp-edits-"));
await writeFile(join(root, "package.json"), "{}");
if (process.env.FLOE_LSP_AMBIENT === "1") {
  await writeFile(join(root, "tsconfig.json"), JSON.stringify({
    compilerOptions: { strict: true, target: "es2022", types: [], noEmit: true },
    files: ["identity.ts"],
  }));
  await writeFile(join(root, "identity.ts"), "export function identity(x: number): number { return x; }\n");
}
const uri = pathToFileURL(join(root, "main.fl")).href;
const child = Bun.spawn([binary, "lsp"], { stdin: "pipe", stdout: "pipe", stderr: "inherit" });
let buffer = Buffer.alloc(0);
const pending: { accept: (v: Message) => boolean; resolve: (v: Message) => void }[] = [];
const messages: Message[] = [];
const reader = (async () => {
  for await (const chunk of child.stdout) {
    buffer = Buffer.concat([buffer, Buffer.from(chunk)]);
    while (true) {
      const end = buffer.indexOf("\r\n\r\n");
      if (end < 0) break;
      const length = Number(/Content-Length: (\d+)/i.exec(buffer.subarray(0, end).toString())![1]);
      if (buffer.length < end + 4 + length) break;
      const message = parseMessage(buffer.subarray(end + 4, end + 4 + length).toString());
      buffer = buffer.subarray(end + 4 + length);
      const index = pending.findIndex(waiter => waiter.accept(message));
      if (index >= 0) pending.splice(index, 1)[0].resolve(message);
      else messages.push(message);
    }
  }
})();
function receive(accept: (v: Message) => boolean): Promise<Message> {
  const index = messages.findIndex(accept);
  if (index >= 0) return Promise.resolve(messages.splice(index, 1)[0]);
  const { promise, resolve } = Promise.withResolvers<Message>();
  pending.push({ accept, resolve });
  return promise;
}
function send(method: string, params: unknown, id?: number) {
  const body = JSON.stringify({ jsonrpc: "2.0", method, params, ...(id === undefined ? {} : { id }) });
  child.stdin.write(`Content-Length: ${Buffer.byteLength(body)}\r\n\r\n${body}`);
}
async function flush() { await child.stdin.flush(); }
const timeout = setTimeout(() => { child.kill(); throw new Error("LSP benchmark timed out"); }, Number(process.env.FLOE_LSP_TIMEOUT_MS ?? 30000));
try {
  send("initialize", { capabilities: {} }, 1);
  await flush();
  await receive(message => message.id === 1);
  send("initialized", {});
  const functions = Number(process.env.FLOE_LSP_FUNCTIONS ?? 1800);
  const burst = Number(process.env.FLOE_LSP_BURST ?? 16);
  const trials = Number(process.env.FLOE_LSP_TRIALS ?? 5);
  if (![functions, burst, trials].every(value => Number.isSafeInteger(value) && value >= 1)) throw new Error("Expected positive function, burst and trial counts");
  const foreign = process.env.FLOE_LSP_AMBIENT === "1"
    ? 'import { identity } from "./identity"\nconst foreign: number = identity(42)\n'
    : "";
  const source = foreign + Array.from({ length: functions }, (_, i) => `export fn f${i}(x: number): number { x + ${i} }`).join("\n") + "\n";
  send("textDocument/didOpen", { textDocument: { uri, languageId: "floe", version: 1, text: source } });
  await flush();
  const initial = await receive(message => message.method === "textDocument/publishDiagnostics" && message.params?.version === 1);
  validateDiagnostics(initial);
  const documents = Number(process.env.FLOE_LSP_DOCUMENTS ?? 1);
  if (!Number.isSafeInteger(documents) || documents < 1) throw new Error("Expected positive document count");
  const documentUris = [uri];
  for (let document = 1; document < documents; document++) {
    const documentUri = pathToFileURL(join(root, `open-${document}.fl`)).href;
    documentUris.push(documentUri);
    send("textDocument/didOpen", { textDocument: { uri: documentUri, languageId: "floe", version: 1, text: source } });
    await flush();
    // Drain each publication, retaining every document in the server.
    const diagnostic = await receive(message => message.method === "textDocument/publishDiagnostics" && message.params?.uri === documentUri && message.params?.version === 1);
    validateDiagnostics(diagnostic);
  }
  const tails: number[] = [];
  const rssSamplesKiB: number[] = [];
  const dependencyEditMs: number[] = [];
  let version = 1;
  for (let trial = 0; trial < trials; trial++) {
    const dependencyStart = performance.now();
    const dependencyChanges = process.env.FLOE_LSP_DEPENDENCY_CHANGES === "1";
    const incompatible = dependencyChanges && trial % 2 === 0;
    if (dependencyChanges) {
      if (!foreign) throw new Error("Dependency changes require FLOE_LSP_AMBIENT=1");
      await writeFile(join(root, "identity.ts"), incompatible
        ? 'export function identity(x: number): string { return String(x); }\n'
        : `export function identity(x: number): number { return x + ${trial}; }\n`);
      send("workspace/didChangeWatchedFiles", { changes: [{ uri: pathToFileURL(join(root, "identity.ts")).href, type: 2 }] });
      await flush();
      // Complete the watched dependency cascade before editing main or changing
      // the signature again. Each retained buffer must publish the new contract.
      for (const documentUri of documentUris) {
        const diagnostic = await receive(message => message.method === "textDocument/publishDiagnostics" &&
          message.params?.uri === documentUri && message.params?.version === (documentUri === uri ? version : 1));
        validateDiagnostics(diagnostic, incompatible);
      }
    }
    let start = performance.now();
    for (let edit = 0; edit < burst; edit++) {
      version++;
      start = performance.now();
      send("textDocument/didChange", { textDocument: { uri, version }, contentChanges: [{ text: source + `const newest = ${version}\n` }] });
      await flush();
      if (edit + 1 < burst) await Bun.sleep(1);
    }
    const diagnostic = await receive(message => message.method === "textDocument/publishDiagnostics" && message.params?.uri === uri && message.params?.version === version);
    tails.push(performance.now() - start);
    if (dependencyChanges) dependencyEditMs.push(performance.now() - dependencyStart);
    validateDiagnostics(diagnostic, incompatible);
    const sample = await readFile(`/proc/${child.pid}/status`, "utf8");
    rssSamplesKiB.push(Number(/VmRSS:\s+(\d+)/.exec(sample)![1]));
  }
  const status = await readFile(`/proc/${child.pid}/status`, "utf8");
  console.log(JSON.stringify({ binary, sourceBytes: Buffer.byteLength(source), edits: burst * trials, tailMs: tails, maxTailMs: Math.max(...tails), dependencyEditMs, rssSamplesKiB, rssKiB: Number(/VmRSS:\s+(\d+)/.exec(status)![1]), peakKiB: Number(/VmHWM:\s+(\d+)/.exec(status)![1]) }));
} finally {
  clearTimeout(timeout);
  child.kill();
  await child.exited;
  await reader;
  await rm(root, { recursive: true, force: true });
}
