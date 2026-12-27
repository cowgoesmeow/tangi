import { mock } from 'bun:test';
import assert from 'node:assert/strict';
import type { ExtensionContext } from 'vscode';
import { setImmediate } from 'node:timers/promises';
const uri = (fsPath: string) => ({ fsPath, scheme: 'file', toString: () => fsPath });
const folders = ['a', 'b'].map(name => ({ name, uri: uri(`/projects/${name}`) }));
const documents = folders.map(folder => ({ uri: uri(`${folder.uri.fsPath}/main.fl`), languageId: 'floe', version: 1, isDirty: false, isUntitled: false }));
const handlers = new Map<string, () => Promise<void>>();
type Callback = (...args: unknown[]) => unknown;
const listeners: Record<string, Callback> = {};
const listen = (name: string) => (callback: Callback) => { listeners[name] = callback; return { dispose() {} }; };
type Client = { id: string; disposed: boolean; server: { command: string } };
const clients: Client[] = [], watches: { disposed: boolean }[] = [], notices: string[] = [], outputs: string[] = [], published: unknown[][] = [];
const pending: ((error: Error | null, stdout: string, stderr: string) => void)[] = [];
const status = { tooltip: '', show() {}, hide() {}, dispose() {} };
const window = {
  activeTextEditor: { document: documents[0] }, createStatusBarItem: () => status,
  onDidChangeActiveTextEditor: listen('editor'),
  createOutputChannel: () => ({ dispose() {}, clear() {}, appendLine() {}, append: (value: string) => outputs.push(value), show() {} }),
  showInformationMessage: async (message: string) => { notices.push(message); },
  showErrorMessage: async (message: string) => { throw new Error(message); },
  showWarningMessage: async () => {},
};
const workspace = {
  isTrusted: true, workspaceFolders: folders, textDocuments: documents,
  getWorkspaceFolder: (value: { fsPath: string }) => folders.find(folder => value.fsPath.startsWith(folder.uri.fsPath)),
  getConfiguration: () => ({ get: <T>(_key: string, fallback: T) => fallback }),
  createFileSystemWatcher: () => { const watcher = { disposed: false, dispose() { this.disposed = true; } }; watches.push(watcher); return watcher; },
  onDidGrantWorkspaceTrust: listen('trust'), onDidChangeWorkspaceFolders: listen('folders'),
  onDidChangeConfiguration: listen('config'), onDidChangeTextDocument: listen('change'), onDidCloseTextDocument: listen('close'),
};
mock.module('vscode', () => ({
  window, workspace, commands: { registerCommand: (id: string, callback: () => Promise<void>) => { handlers.set(id, callback); return { dispose() {} }; }, executeCommand: async () => {} },
  StatusBarAlignment: { Left: 0 }, Uri: { file: uri },
  RelativePattern: class { constructor(public folder: unknown, public pattern: string) {} },
  languages: { createDiagnosticCollection: () => ({ dispose() {}, clear() {}, set: (...args: unknown[]) => published.push(args) }) },
}));
mock.module('vscode-languageclient/node', () => ({ State: { Running: 2, Starting: 1 }, LanguageClient: class {
  disposed = false; callback = (_event: { newState: number }) => {};
  constructor(public id: string, _name: string, public server: { command: string }, public options: unknown) { clients.push(this); }
  onDidChangeState(callback: (event: { newState: number }) => void) { this.callback = callback; }
  async start() { this.callback({ newState: 2 }); }
  async dispose() { this.disposed = true; }
} }));
mock.module('../src/discovery', () => ({ discover: async ({ cwd }: { cwd: string }) => ({ path: `${cwd}/floe`, version: '0.32.0', source: 'Project' }) }));
mock.module('../src/install', () => ({ bundledVersion: '0.32.0', cachedCompiler: async () => undefined }));
mock.module('../src/tasks', () => ({ projectRoot: async (file: string) => file.slice(0, file.lastIndexOf('/')), contains: (root: string, file: string) => file.startsWith(root + '/'), diagnostics: () => [], nearestTest: () => undefined }));
mock.module('node:util', () => ({ promisify: () => () => {
  const { promise, resolve, reject } = Promise.withResolvers<{ stdout: string; stderr: string }>();
  pending.push((error, stdout, stderr) => {
    if (error) reject(error);
    else resolve({ stdout, stderr });
  });
  return promise;
} }));
// Load after installing editor/process mocks; a static import binds real APIs.
const { activate, deactivate } = await import('../src/extension');
// The extension context is intentionally limited to the APIs exercised here.
const context = { globalStorageUri: uri('/storage'), subscriptions: [] } as unknown as ExtensionContext;
await activate(context);
assert.equal(clients.length, 1);
window.activeTextEditor = { document: documents[1] };
listeners.editor(window.activeTextEditor);
await handlers.get('floe.compilerInfo')!();
assert.equal(clients.length, 2);
assert.equal(clients[0].disposed, false);
assert.equal(clients[0].server.command, '/projects/a/floe');
assert.equal(clients[1].server.command, '/projects/b/floe');
assert.notEqual(clients[0].id, clients[1].id);
window.activeTextEditor = { document: documents[0] };
listeners.editor(window.activeTextEditor);
assert.match(status.tooltip, /projects\/a\/floe/);
await handlers.get('floe.restartServer')!();
assert.equal(clients[0].disposed, true);
assert.equal(clients[1].disposed, false);
const first = handlers.get('floe.check')!();
await setImmediate();
const second = handlers.get('floe.build')!();
await setImmediate();
pending[1](null, 'new result', '');
await second;
pending[0](null, 'old result', '');
await first;
assert.deepEqual(outputs, ['new result']);
assert.equal(notices.filter(message => message === 'Floe check passed.').length, 0);
const edited = handlers.get('floe.test')!();
await setImmediate();
documents[0].version++;
listeners.change({ document: documents[0] });
pending[2](null, 'edited result', '');
await edited;
assert.deepEqual(outputs, ['new result']);
listeners.folders({ removed: [folders[1]], added: [] });
await setImmediate();
assert.equal(clients[1].disposed, true);
await deactivate();
assert(clients.every(client => client.disposed));
assert(watches.every(watcher => watcher.disposed));
assert.deepEqual(published, []);
