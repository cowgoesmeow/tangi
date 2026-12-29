import { mock } from 'bun:test';
import assert from 'node:assert/strict';
import type { ExtensionContext, TextDocument, CancellationToken, CodeAction, WorkspaceEdit } from 'vscode';
import type { Middleware } from 'vscode-languageclient/node';
import { setImmediate } from 'node:timers/promises';
class Uri {
  scheme = 'file';
  constructor(public fsPath: string) {}
  toString() { return this.fsPath; }
  static file(path: string) { return new Uri(path); }
  static parse(path: string) { return new Uri(path); }
}
const uri = Uri.file;
const folders = ['a', 'b'].map(name => ({ name, uri: uri(`/projects/${name}`) }));
const documents = folders.map(folder => ({ uri: uri(`${folder.uri.fsPath}/main.tg`), languageId: 'tangi', version: 1, isDirty: false, isUntitled: false, isClosed: false }));
const handlers = new Map<string, () => Promise<void>>();
type Callback = (...args: unknown[]) => unknown;
const listeners: Record<string, Callback> = {};
const listen = (name: string) => (callback: Callback) => { listeners[name] = callback; return { dispose() {} }; };
type Client = { id: string; disposed: boolean; server: { command: string }; options: { middleware: Middleware } };
let transition: ((id: string, method: string, path: string) => void) | undefined;
const clients: Client[] = [], watches: { disposed: boolean }[] = [], notices: string[] = [], outputs: string[] = [], published: unknown[][] = [];
const pending: ((error: Error | null, stdout: string, stderr: string) => void)[] = [];
let startGate: { root: string; promise: Promise<void> } | undefined;
const discoveries: { cwd: string; version: string; useMise: boolean }[] = [];
const taskExecutables: string[] = [];
let standaloneVersion = '0.32.0';
let firstRun = false;
let policy: string | undefined;
let downloads = 0;
const status = { tooltip: '', show() {}, hide() {}, dispose() {} };
const window = {
  withProgress: (_options: unknown, install: () => Promise<string>) => install(),
  activeTextEditor: { document: documents[0] }, createStatusBarItem: () => status,
  onDidChangeActiveTextEditor: listen('editor'),
  createOutputChannel: () => ({ dispose() {}, clear() {}, appendLine() {}, append: (value: string) => outputs.push(value), show() {} }),
  showInformationMessage: async (message: string) => { notices.push(message); },
  showErrorMessage: async (message: string) => { throw new Error(message); },
  showWarningMessage: async () => {},
};
let appliedEdits = 0;
const workspace = {
  applyEdit: async () => { appliedEdits++; return true; },
  openTextDocument: async (target: Uri) => {
    const document = documents.find(document => document.uri.toString() === target.toString());
    assert(document, 'unknown edit target');
    return document;
  },
  isTrusted: true, workspaceFolders: folders, textDocuments: documents,
  getWorkspaceFolder: (value: { fsPath: string }) => workspace.workspaceFolders
    .filter(folder => value.fsPath === folder.uri.fsPath || value.fsPath.startsWith(folder.uri.fsPath + '/'))
    .sort((a, b) => b.uri.fsPath.length - a.uri.fsPath.length)[0],
  getConfiguration: (_section: string, scope?: Uri) => ({
    get: <T>(key: string, fallback: T) => {
      if (key === 'compiler.checkForUpdates') return false;
      if (key === 'compiler.autoInstall' && policy) return policy;
      if (scope?.fsPath === '/projects/b' && key === 'compiler.version') return '0.32.0';
      if (scope?.fsPath === '/another' && key === 'compiler.version') return standaloneVersion;
      if (scope?.fsPath === '/projects/b' && key === 'compiler.useMise') return false;
      return fallback;
    },
  }),
  createFileSystemWatcher: () => { const watcher = { disposed: false, onDidCreate() {}, onDidChange() {}, onDidDelete() {}, dispose() { this.disposed = true; } }; watches.push(watcher); return watcher; },
  onDidOpenTextDocument: listen('open'),
  onDidGrantWorkspaceTrust: listen('trust'), onDidChangeWorkspaceFolders: listen('folders'),
  onDidChangeConfiguration: listen('config'), onDidChangeTextDocument: listen('change'), onDidCloseTextDocument: listen('close'),
};
mock.module('../src/everyday', () => ({ registerEveryday() {} }));
mock.module('../src/restricted', () => ({ registerRestricted: () => ({ dispose() {} }) }));
mock.module('vscode', () => ({
  window, workspace, commands: { registerCommand: (id: string, callback: () => Promise<void>) => { handlers.set(id, callback); return { dispose() {} }; }, executeCommand: async () => {} },
  ProgressLocation: { Notification: 15 },
  StatusBarAlignment: { Left: 0 }, Uri,
  RelativePattern: class { constructor(public folder: unknown, public pattern: string) {} },
  languages: { createDiagnosticCollection: () => ({ dispose() {}, clear() {}, set: (...args: unknown[]) => published.push(args) }) },
}));
mock.module('vscode-languageclient/node', () => ({ State: { Running: 2, Starting: 1 }, LanguageClient: class {
  disposed = false; callback = (_event: { newState: number }) => {};
  constructor(public id: string, _name: string, public server: { command: string }, public options: { middleware: Middleware }) { clients.push(this); }
  code2ProtocolConverter = {
    asOpenTextDocumentParams: (doc: TextDocument) => doc.uri.fsPath,
    asCloseTextDocumentParams: (doc: TextDocument) => doc.uri.fsPath,
  };
  async sendNotification(method: string, path: string) { transition?.(this.id, method, path); }
  onDidChangeState(callback: (event: { newState: number }) => void) { this.callback = callback; }
  getFeature(method: string) {
    assert.equal(method, 'textDocument/formatting');
    return { getProvider: () => ({ provideDocumentFormattingEdits: () => [this.server.command] }) };
  }
  async start() {
    if (startGate && this.server.command === startGate.root + '/tangi') await startGate.promise;
    this.callback({ newState: 2 });
  }
  async dispose() { this.disposed = true; }
} }));
mock.module('../src/discovery', () => ({ discover: async (options: { cwd: string; version: string; useMise: boolean }) => {
  discoveries.push(options);
  if (firstRun) return undefined;
  return { path: `${options.cwd}/tangi`, version: options.version, source: 'Project' };
} }));
mock.module('../src/install', () => ({
  releases: {}, bundledVersion: '0.32.0', cachedCompiler: async () => undefined,
  installCompiler: async () => {
    assert(firstRun && workspace.isTrusted, 'unexpected compiler installation');
    downloads++;
    return '/storage/tangi';
  },
}));
mock.module('../src/tasks', () => ({
  projectRoot: async (file: string) => file.slice(0, file.lastIndexOf('/')),
  contains: (root: string, file: string) => file.startsWith(root + '/'),
  diagnostics: () => [], nearestTest: () => undefined,
  run: (executable: string) => {
    taskExecutables.push(executable);
    const { promise, resolve, reject } = Promise.withResolvers<{ stdout: string; stderr: string }>();
    pending.push((error, stdout, stderr) => {
      if (error) reject(error);
      else resolve({ stdout, stderr });
    });
    return promise;
  },
}));
const linkedInputs = new Map([['/linked/dependency.tg', 'const value = 1']]);
mock.module('../src/inputs', () => ({
  ownerRoot: (file: string) => workspace.getWorkspaceFolder(uri(file))?.uri.fsPath ?? file.slice(0, file.lastIndexOf('/')),
  collectInputs: async (root: string) => {
    const before = new Map(linkedInputs);
    return {
      has: (file: string) => before.has(file),
      affects: (file: string) => before.has(file) || file.startsWith(root + '/'),
      current: async () => before.size === linkedInputs.size && [...before].every(([key, value]) => linkedInputs.get(key) === value),
    };
  },
}));
// Load after installing editor/process mocks; a static import binds real APIs.
const { activate, deactivate } = await import('../src/extension');
// The extension context is intentionally limited to the APIs exercised here.
const context = { globalState: { get: () => undefined }, globalStorageUri: uri('/storage'), subscriptions: [] } as unknown as ExtensionContext;
await activate(context);
assert.equal(clients.length, 1);
window.activeTextEditor = { document: documents[1] };
listeners.editor(window.activeTextEditor);
await handlers.get('tangi.compilerInfo')!();
assert.equal(clients.length, 2);
assert(discoveries.some(options => options.cwd === '/projects/b' &&
  options.version === '0.32.0' && !options.useMise));
assert.equal(clients[0].disposed, false);
assert.equal(clients[0].server.command, '/projects/a/tangi');
assert.equal(clients[1].server.command, '/projects/b/tangi');
assert.notEqual(clients[0].id, clients[1].id);
window.activeTextEditor = { document: documents[0] };
listeners.editor(window.activeTextEditor);
assert.match(status.tooltip, /projects\/a\/tangi/);
await handlers.get('tangi.restartServer')!();
assert.equal(clients[0].disposed, true);
assert.equal(clients[1].disposed, false);
const first = handlers.get('tangi.check')!();
await setImmediate();
const second = handlers.get('tangi.build')!();
await setImmediate();
pending[1](null, 'new result', '');
await second;
pending[0](null, 'old result', '');
await first;
assert.deepEqual(outputs, ['new result']);
assert.equal(notices.filter(message => message === 'Tangi check passed.').length, 0);
const edited = handlers.get('tangi.test')!();
await setImmediate();
documents[0].version++;
listeners.change({ document: documents[0] });
pending[2](null, 'edited result', '');
await edited;
assert.deepEqual(outputs, ['new result']);
const unrelated = handlers.get('tangi.check')!();
await setImmediate();
documents[1].version++;
listeners.change({ document: documents[1] });
listeners.close(documents[1]);
pending[3](null, 'unrelated changes preserved', '');
await unrelated;
assert.deepEqual(outputs, ['new result', 'unrelated changes preserved']);
const closed = handlers.get('tangi.check')!();
await setImmediate();
listeners.close(documents[0]);
pending[4](null, 'closed input result', '');
await closed;
assert.deepEqual(outputs, ['new result', 'unrelated changes preserved']);
const linked = handlers.get('tangi.check')!();
await setImmediate();
linkedInputs.set('/linked/dependency.tg', 'const value = 2');
pending[5](null, 'stale linked result', '');
await linked;
assert.deepEqual(outputs, ['new result', 'unrelated changes preserved']);

assert(taskExecutables.every(executable => executable === clients.at(-1)!.server.command),
  'task and owning server executable disagree');
const nested = { name: 'nested', uri: uri('/projects/a/nested') };
const nestedDocument = { ...documents[0], uri: uri(nested.uri.fsPath + '/main.tg') };
documents.push(nestedDocument);
const ownerBefore = clients.at(-1)!;
const token = {} as CancellationToken;
const editGate = Promise.withResolvers<never[]>();
const staleFormatting = ownerBefore.options.middleware.provideDocumentFormattingEdits!(
  documents[0] as unknown as TextDocument, {} as never, token, () => editGate.promise);
documents[0].version++;
editGate.resolve([]);
assert.equal(await staleFormatting, undefined, 'late formatting survived a document edit');
const action = { title: 'Import helper' };
await ownerBefore.options.middleware.provideCodeActions!(
  documents[0] as unknown as TextDocument, {} as never, {} as never, token, async () => [action]);
documents[0].version++;
const resolvedAction = await ownerBefore.options.middleware.resolveCodeAction!(
  action, token, () => assert.fail('obsolete action was resolved'));
assert.equal(resolvedAction, undefined, 'obsolete quick fix survived selection delay');
// Load only after installing the real-editor API boundary mocks.
const { applyCurrentAction } = await import('../src/ownership');
const ready: CodeAction = { title: 'Import helper', edit: { entries: () => [] } as unknown as WorkspaceEdit };
await ownerBefore.options.middleware.provideCodeActions!(
  documents[0] as unknown as TextDocument, {} as never, {} as never, token, async () => [ready]);
assert.equal(ready.edit, undefined, 'unguarded edit escaped to the editor');
assert.equal(ready.command?.command, 'tangi.applyCurrentAction');
documents[1].version++;
documents[1].isClosed = true;
await applyCurrentAction(ready.command!.arguments![0]);
assert.equal(appliedEdits, 1, 'current action was not applied');
documents[1].isClosed = false;
documents[0].version++;
await applyCurrentAction(ready.command!.arguments![0]);
assert.equal(appliedEdits, 1, 'selected stale action applied an edit');
const targeted: CodeAction = { title: 'Update imported helper', edit: {
  entries: () => [[documents[1].uri, []]],
} as unknown as WorkspaceEdit };
await ownerBefore.options.middleware.provideCodeActions!(
  documents[0] as unknown as TextDocument, {} as never, {} as never, token, async () => [targeted]);
documents[1].version++;
await applyCurrentAction(targeted.command!.arguments![0]);
assert.equal(appliedEdits, 1, 'action applied edits to a changed target');
const document = nestedDocument as unknown as TextDocument;
let calls = 0;
const opened = async () => { ++calls; };
await ownerBefore.options.middleware.didOpen!(document, opened);
assert.equal(calls, 1);
const gate = Promise.withResolvers<void>();
startGate = { root: nested.uri.fsPath, promise: gate.promise };
workspace.workspaceFolders.push(nested);
listeners.folders({ removed: [], added: [nested] });
await setImmediate();
const child = clients.find(client => client.server.command === nested.uri.fsPath + '/tangi')!;
assert(child, 'new nested owner did not start for an existing document');
await ownerBefore.options.middleware.didOpen!(document, opened);
assert.equal(calls, 2, 'parent stopped synchronizing nested workspace overlays');
await child.options.middleware.didOpen!(document, opened);
assert.equal(calls, 3);
await ownerBefore.options.middleware.provideHover!(document, {} as never, token, () => { ++calls; return undefined; });
const formatted = await ownerBefore.options.middleware.provideDocumentFormattingEdits!(
  document, {} as never, token, () => assert.fail('parent formatted the nested document'));
assert.deepEqual(formatted, ['/projects/a/nested/tangi']);
ownerBefore.options.middleware.handleDiagnostics!(document.uri, [], () => { ++calls; });
assert.equal(calls, 3, 'parent handled a nested language feature or diagnostics');
await child.options.middleware.provideHover!(document, {} as never, token, () => { ++calls; return undefined; });
const event = { uri: '/other/dependency.tg', type: 2 as const };
const watch = child.options.middleware.workspace?.didChangeWatchedFile;
if (watch) await watch(event, opened);
else await opened();
assert.equal(calls, 5);
const external = { ...documents[0], uri: uri('/other/main.tg') };
window.activeTextEditor = { document: external };
listeners.editor(window.activeTextEditor);
await handlers.get('tangi.compilerInfo')!();
const standalone = clients.find(client => client.id === 'tangi:/other');
assert(standalone, 'external Tangi document had no standalone client');
await standalone.options.middleware.didOpen!(external as unknown as TextDocument, opened);
await standalone.options.middleware.didOpen!(document, opened);
assert.equal(calls, 6, 'standalone client should synchronize only its own or linked documents');
let linkedSynchronizations = 0;
const linkedDocument = { ...documents[0], uri: uri('/linked/dependency.tg') } as unknown as TextDocument;
await standalone.options.middleware.didOpen!(linkedDocument, async () => { linkedSynchronizations++; });
await standalone.options.middleware.didChange!({ document: linkedDocument } as never, async () => { linkedSynchronizations++; });
assert.equal(linkedSynchronizations, 2, 'consumer missed unsaved linked overlays');
await standalone.options.middleware.provideHover!(linkedDocument, {} as never, token,
  () => assert.fail('consumer claimed a linked document feature'));
standalone.options.middleware.handleDiagnostics!(linkedDocument.uri, [],
  () => assert.fail('consumer claimed linked document diagnostics'));
const late = { ...external, uri: uri('/linked/late.tg') };
documents.push(late);
const received = (expected: string) => new Promise<void>((resolve, reject) => {
  const deadline = setTimeout(() => reject(new Error('missing ' + expected)), 3000);
  transition = (id, method, path) => {
    if (id === standalone.id && method === 'textDocument/' + expected && path === late.uri.fsPath) {
      clearTimeout(deadline);
      resolve();
    }
  };
  listeners.change({ document: external });
});
linkedInputs.set(late.uri.fsPath, 'export const x = 1');
await received('didOpen');
linkedInputs.delete(late.uri.fsPath);
await received('didClose');
transition = undefined;
documents.pop();
const externalTwo = { ...external, uri: uri('/another/main.tg') };
window.activeTextEditor = { document: externalTwo };
listeners.editor(window.activeTextEditor);
await handlers.get('tangi.compilerInfo')!();
const standaloneTwo = clients.find(client => client.id === 'tangi:/another');
assert(standaloneTwo && standaloneTwo !== standalone, 'standalone projects shared one compiler owner');
assert.equal(standaloneTwo.server.command, '/another/tangi');
assert.equal(standalone.disposed, false, 'opening another standalone project disposed its sibling');
assert(discoveries.some(options => options.cwd === '/another' && options.version === '0.32.0'));
assert(discoveries.some(options => options.cwd === '/other' && options.version === '0.32.0'));
standaloneVersion = '0.32.0';
await handlers.get('tangi.restartServer')!();
assert.equal(standaloneTwo.disposed, true, 'rollback retained the previous server');
assert.equal(standalone.disposed, false, 'rollback disturbed another standalone owner');
assert.equal(discoveries.at(-1)!.version, standaloneVersion);
const rollbackTask = handlers.get('tangi.check')!();
await setImmediate();
assert.equal(discoveries.at(-1)!.version, standaloneVersion, 'task ignored the rolled-back pin');
assert.equal(taskExecutables.at(-1), clients.at(-1)!.server.command, 'rollback task/server path disagreement');
pending[6](null, '', '');
await rollbackTask;
standaloneVersion = '0.32.0';
await handlers.get('tangi.restartServer')!();
assert.equal(discoveries.at(-1)!.version, standaloneVersion, 'upgrade failed to restore the project pin');
const liveBeforeChurn = clients.filter(client => !client.disposed).length;
const watchersBeforeChurn = watches.filter(watcher => !watcher.disposed).length;
for (let cycle = 0; cycle < 3; cycle++) {
  const previous = clients.at(-1)!;
  listeners.close(externalTwo);
  await setImmediate();
  assert(previous.disposed, 'closing the last package document retained its server');
  listeners.editor(window.activeTextEditor);
  await handlers.get('tangi.compilerInfo')!();
  assert.equal(clients.filter(client => !client.disposed).length, liveBeforeChurn);
  assert.equal(watches.filter(watcher => !watcher.disposed).length, watchersBeforeChurn);
}
const pendingDocument = { ...external, uri: uri('/pending/main.tg') };
const pendingStart = Promise.withResolvers<void>();
startGate = { root: '/pending', promise: pendingStart.promise };
window.activeTextEditor = { document: pendingDocument };
listeners.editor(window.activeTextEditor);
await setImmediate();
const abandoned = clients.at(-1)!;
listeners.close(pendingDocument);
await setImmediate();
assert(abandoned.disposed, 'closing during initialization did not stop the pending server');
startGate = undefined;
listeners.editor(window.activeTextEditor);
await handlers.get('tangi.compilerInfo')!();
const reopened = clients.at(-1)!;
assert.notEqual(reopened, abandoned, 'reopen reused a retiring package client');
pendingStart.resolve();
await setImmediate();
assert(abandoned.disposed, 'closed pending start leaked its client');
assert.equal(reopened.disposed, false, 'late disposal stopped the reopened client');
workspace.workspaceFolders = workspace.workspaceFolders.filter(folder => folder !== nested);
listeners.folders({ removed: [nested], added: [] });
let stopped = false;
const stopping = deactivate().then(() => { stopped = true; });
await setImmediate();
assert.equal(stopped, false, 'shutdown abandoned a removed client still starting');
gate.resolve();
await stopping;
assert(child.disposed);
assert(clients.every(client => client.disposed));
assert(watches.every(watcher => watcher.disposed));
assert.deepEqual(published, []);

// A fresh editor must wait for trust and honor the user's download policy.
firstRun = true;
window.activeTextEditor = { document: documents[0] };
workspace.isTrusted = false;
await activate(context);
assert.equal(downloads, 0);
workspace.isTrusted = true;
policy = 'never';
await listeners.trust();
assert.equal(downloads, 0);
policy = 'prompt';
await handlers.get('tangi.restartServer')!();
assert.match(notices.at(-1)!, /Install .* for diagnostics/);
assert.equal(downloads, 0);
policy = undefined;
await handlers.get('tangi.restartServer')!();
assert.equal(downloads, 1);
assert.equal(clients.at(-1)!.server.command, '/storage/tangi');
await deactivate();
