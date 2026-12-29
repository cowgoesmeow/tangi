const vscode = require('vscode');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');
async function until(get, label) {
  const deadline = Date.now() + 30000;
  while (Date.now() < deadline) {
    const value = await get();
    if (value) return value;
    await new Promise(resolve => setTimeout(resolve, 150));
  }
  throw new Error(`Timed out: ${label}`);
}
async function checkWorkspace(root) {
  const project = fs.mkdtempSync(path.join(root, 'mixed-'));
  const write = (file, text) => {
    const target = path.join(project, file);
    fs.mkdirSync(path.dirname(target), { recursive: true });
    fs.writeFileSync(target, text);
    return vscode.Uri.file(target);
  };
  write('package.json', '{"private":true,"workspaces":["apps/*","packages/*"]}');
  write('apps/web/package.json', '{"dependencies":{"@demo/math":"workspace:*","@demo/foreign":"workspace:*"}}');
  write('packages/math/package.json', '{"name":"@demo/math","exports":{".":{"tangi":"./index.tg"}}}');
  const library = write('packages/math/index.tg', 'export fn read(): number { 42 }\n');
  write('packages/foreign/package.json', '{"name":"@demo/foreign","exports":{".":{"source":"./index.ts"}}}');
  write('packages/foreign/index.ts', 'export function echo(value: number): number { return value; }\n');
  fs.mkdirSync(path.join(project, 'node_modules/@demo'), { recursive: true });
  for (const name of ['math', 'foreign']) {
    fs.symlinkSync(path.join(project, 'packages', name), path.join(project, 'node_modules/@demo', name), 'dir');
  }
  const source = 'import { read } from "@demo/math"\nimport { echo } from "@demo/foreign"\nexport const answer = echo(read())\n';
  const uri = write('apps/web/main.tg', source);
  const doc = await vscode.workspace.openTextDocument(uri);
  await vscode.window.showTextDocument(doc);
  const dependency = await vscode.workspace.openTextDocument(library);
  await vscode.window.showTextDocument(dependency, {preview: false});
  await vscode.window.showTextDocument(doc, {preview: false});
  const at = doc.positionAt(source.lastIndexOf('read') + 1);
  await until(async () => {
    const locations = await vscode.commands.executeCommand('vscode.executeDefinitionProvider', uri, at);
    return locations?.some(loc => (loc.uri ?? loc.targetUri).fsPath === library.fsPath);
  }, 'workspace package definition');
  await until(async () => {
    const symbols = await vscode.commands.executeCommand('vscode.executeDocumentSymbolProvider', library);
    return symbols?.some(item => item.name.startsWith('read'));
  }, 'workspace dependency symbols');
  const rename = await vscode.commands.executeCommand('vscode.executeDocumentRenameProvider', uri, at, 'load');
  assert.equal(rename.get(library).length, 1);
  assert.equal(rename.get(uri).length, 2);
  const importError = () => vscode.languages.getDiagnostics(uri).some(d =>
    d.severity === vscode.DiagnosticSeverity.Error && d.range.start.line === 2);
  const updateDependency = async text => {
    const change = new vscode.WorkspaceEdit();
    change.replace(library, dependency.lineAt(0).range, text);
    assert(await vscode.workspace.applyEdit(change));
    if (!process.env.TANGI_SMOKE_CANDIDATE) assert(await dependency.save());
  };
  await updateDependency('export fn read(): string { "changed" }');
  await until(importError, 'dependency mismatch in the open consumer');
  await updateDependency('export fn read(): number { 42 }');
  await until(() => !importError(), 'repaired dependency');
  assert(await dependency.save());
  for (const [prefix, label] of [['[1, 2] |> ma', 'map'], ['Array.ma', 'map'], ['ech', 'echo']]) {
    const change = new vscode.WorkspaceEdit();
    change.replace(uri, new vscode.Range(new vscode.Position(0, 0), doc.positionAt(doc.getText().length)), `const example = ${prefix}`);
    assert(await vscode.workspace.applyEdit(change));
    await until(async () => {
      const result = await vscode.commands.executeCommand('vscode.executeCompletionItemProvider', uri, doc.positionAt(doc.getText().length), undefined, 50);
      return result?.items.some(item => (typeof item.label === 'string' ? item.label : item.label.label) === label &&
        (label === 'map' || item.additionalTextEdits?.some(edit => edit.newText.includes('import { echo } from "@demo/foreign"'))));
    }, `workspace completion: ${label}`);
  }
  await doc.save();
}
// Each wrapper logs the compiler actually invoked, independently of extension metadata.
async function checkPins(root) {
  const { execFileSync } = require('node:child_process');
  const pins = JSON.parse(process.env.TANGI_SMOKE_PINS);
  const log = process.env.TANGI_PIN_LOG;
  const projects = [];
  for (const [i, parent] of [root, root, path.dirname(root), path.dirname(root)].entries()) {
    const dir = fs.mkdtempSync(path.join(parent, 'pin-'));
    fs.writeFileSync(path.join(dir, 'package.json'), '{}');
    const entry = path.join(dir, 'main.tg');
    fs.writeFileSync(entry, 'export const value = 42\n');
    const pin = version => {
      fs.writeFileSync(path.join(dir, 'mise.toml'), '[tools]\n"github:cowgoesmeow/tangi" = "' + version + '"\n');
      execFileSync('mise', ['trust', 'mise.toml'], {cwd: dir});
    };
    const version = pins[i % 2];
    pin(version);
    const doc = await vscode.workspace.openTextDocument(entry);
    projects.push({dir, doc, pin, version});
    await vscode.window.showTextDocument(doc, {preview: false});
    await vscode.commands.executeCommand('tangi.restartServer');
    await until(() => fs.readFileSync(log, 'utf8').includes(version + ' lsp ' + dir), 'pinned language server ' + dir);
  }
  for (const {dir, doc, pin, version} of projects) {
    await vscode.window.showTextDocument(doc);
    for (const expected of [version, ...pins.slice().reverse()]) {
      fs.writeFileSync(log, '');
      pin(expected);
      await vscode.commands.executeCommand('tangi.restartServer');
      await vscode.commands.executeCommand('tangi.check');
      await until(() => ['lsp', 'check'].every(command => fs.readFileSync(log, 'utf8').includes(expected + ' ' + command + ' ' + dir)), 'pinned task and LSP ' + dir);
    }
  }
}
async function checkLinkedTasks(root) {
  const base = fs.mkdtempSync(path.join(root, 'stale-'));
  const project = path.join(base, 'app');
  fs.mkdirSync(project);
  fs.writeFileSync(path.join(project, 'package.json'), '{}');
  const linked = path.join(base, 'linked.ts');
  const write = (target, n) => fs.writeFileSync(target, 'export const value: number = ' + n + ';\n');
  write(linked, 0);
  const uri = vscode.Uri.file(path.join(project, 'main.tg'));
  fs.writeFileSync(uri.fsPath, 'import { value } from "../linked"\nexport const invalid: string = value\n');
  const doc = await vscode.workspace.openTextDocument(uri);
  const hold = path.join(project, '.hold');
  const finished = path.join(project, '.finished');
  for (const [file, expected] of [[linked, false], [path.join(base, 'unrelated.ts'), true]]) {
    await vscode.window.showTextDocument(doc);
    fs.rmSync(finished, {force:true});
    fs.writeFileSync(hold, '');
    const task = vscode.commands.executeCommand('tangi.check');
    try {
      await until(() => fs.existsSync(finished), 'compiler completed behind publication barrier');
      write(file, 123);
    } finally { fs.rmSync(hold, {force:true}); }
    await task;
    assert.equal(vscode.languages.getDiagnostics(uri).some(d => d.source === 'Tangi tasks' && d.range.start.line === 1), expected, 'late linked task: ' + file);
  }
}
async function checkTasks(root) {
  const project = fs.mkdtempSync(path.join(root, 'tasks-'));
  fs.writeFileSync(path.join(project, 'package.json'), '{}');
  fs.mkdirSync(path.join(project, 'nested'));
  fs.writeFileSync(path.join(project, 'nested/tsconfig.json'), '{}');
  const uri = vscode.Uri.file(path.join(project, 'nested/main.tg'));
  fs.writeFileSync(uri.fsPath, 'const broken: number = "wrong"\ntest "checked" { assert broken == 1 }\n');
  const document = await vscode.workspace.openTextDocument(uri);
  const editor = await vscode.window.showTextDocument(document);
  for (const command of ['check', 'build', 'test']) {
    await vscode.commands.executeCommand(`tangi.${command}`);
    const failures = vscode.languages.getDiagnostics(uri).filter(d => d.source === 'Tangi tasks');
    assert(failures.length > 0, `${command}: missing structured task diagnostics`);
    assert.equal(failures[0].range.start.line, 0);
    assert(failures[0].range.start.character > 0, `${command}: missing column`);
  }
  const replace = async text => {
    const edit = new vscode.WorkspaceEdit();
    edit.replace(uri, new vscode.Range(new vscode.Position(0, 0), document.positionAt(document.getText().length)), text);
    assert(await vscode.workspace.applyEdit(edit));
  };
  await replace('/* outer /* inner */ { */\ntest "selected \\u{1F680}" {\n  assert false\n}\ntest "selected \\u{1F680} sibling" { assert false }\n');
  await document.save();
  await vscode.window.showTextDocument(document);
  editor.selection = new vscode.Selection(2, 3, 2, 3);
  await vscode.commands.executeCommand('tangi.testNearest');
  const nearestFailures = vscode.languages.getDiagnostics(uri).filter(d =>
    d.source === 'Tangi tasks' && d.severity === vscode.DiagnosticSeverity.Error);
  assert.equal(nearestFailures.length, 1, 'nearest did not execute exactly the selected failing test');
  assert.equal(nearestFailures[0].range.start.line, 2, 'nearest reported the sibling or no matching test');
  assert.equal(nearestFailures[0].range.start.character, 2, 'nearest lost the assertion column');
  assert(nearestFailures[0].message.includes('assertion failed'), 'nearest failed before executing the assertion');
  await vscode.commands.executeCommand('tangi.test');
  const failures = vscode.languages.getDiagnostics(uri).filter(d =>
    d.source === 'Tangi tasks' && d.severity === vscode.DiagnosticSeverity.Error);
  assert.deepEqual(failures.map(d => d.range.start.line).sort(), [2, 4],
    'full test run did not execute both failing tests');
  await replace('export const saved: number = 42\n');
  // A dirty buffer must not clear the previous task result or run the stale file.
  await vscode.commands.executeCommand('tangi.check');
  assert(vscode.languages.getDiagnostics(uri).some(d => d.source === 'Tangi tasks'),
    'dirty buffer task ignored the unsaved-input guard');
  await document.save();
  await vscode.commands.executeCommand('tangi.check');
  assert.equal(vscode.languages.getDiagnostics(uri).filter(d => d.source === 'Tangi tasks').length, 0);
  await vscode.commands.executeCommand('tangi.build');
  assert(fs.existsSync(path.join(project, '.tangi/nested/main.ts')),
    'build used nested tsconfig or VS Code workspace root instead of package root');
  if (process.env.PREVIOUS_TANGI) {
    const config = vscode.workspace.getConfiguration('tangi');
    const previous = config.get('serverPath');
    try {
      await config.update('serverPath', process.env.PREVIOUS_TANGI, vscode.ConfigurationTarget.Global);
      fs.unlinkSync(path.join(project, '.tangi/nested/main.ts'));
      await vscode.commands.executeCommand('tangi.build');
      assert(fs.existsSync(path.join(project, '.tangi/nested/main.ts')), 'older project compiler could not build');
    } finally {
      await config.update('serverPath', previous, vscode.ConfigurationTarget.Global);
    }
  }
}
exports.run = async function () {
  const extension = vscode.extensions.getExtension('cowgoesmoo.tangi');
  assert(extension, 'Packaged extension installed');
  assert.equal(extension.packageJSON.version, process.env.TANGI_SMOKE_VERSION);
  assert(!extension.extensionPath.includes('driver'), 'Must test installed artifact');
  await extension.activate();
  if (process.env.TANGI_SMOKE_TASKS_ONLY) {
    await checkTasks(process.env.TANGI_SMOKE_PROJECT);
    fs.writeFileSync(process.env.TANGI_SMOKE_RESULT, JSON.stringify({ tasks: true }));
    return;
  }
  const uri = vscode.Uri.file(path.join(process.env.TANGI_SMOKE_PROJECT, 'main.tg'));
  const opened = performance.now();
  const document = await vscode.workspace.openTextDocument(uri);
  await vscode.window.showTextDocument(document);
  assert.equal(document.languageId, 'tangi');
  const diagnostics = await until(() => vscode.languages.getDiagnostics(uri).find(d => d.severity === vscode.DiagnosticSeverity.Error), 'type diagnostics');
  const firstDiagnosticMs = Math.round(performance.now() - opened);
  const grammar = JSON.parse(fs.readFileSync(path.join(extension.extensionPath, 'syntaxes/tangi.tmLanguage.json'), 'utf8'));
  assert.equal(grammar.scopeName, 'source.tangi');
  assert(grammar.patterns.length > 0);
  const textmate = require(path.join(process.env.TANGI_SMOKE_MODULES, 'vscode-textmate/release/main.js'));
  const oniguruma = require(path.join(process.env.TANGI_SMOKE_MODULES, 'vscode-oniguruma/release/main.js'));
  const wasm = fs.readFileSync(path.join(process.env.TANGI_SMOKE_MODULES, 'vscode-oniguruma/release/onig.wasm'));
  await oniguruma.loadWASM(wasm.buffer.slice(wasm.byteOffset, wasm.byteOffset + wasm.byteLength));
  const registry = new textmate.Registry({
    onigLib: Promise.resolve({ createOnigScanner: patterns => new oniguruma.OnigScanner(patterns), createOnigString: value => new oniguruma.OnigString(value) }),
    loadGrammar: async scope => scope === 'source.tangi' ? grammar : null
  });
  const loaded = await registry.loadGrammar('source.tangi');
  const tokens = loaded.tokenizeLine('fn greeting(name: string): string { "hello" }').tokens;
  assert(tokens.some(token => token.scopes.includes('storage.type.function.tangi')), 'Function keyword highlighting');
  assert(tokens.some(token => token.scopes.some(scope => scope.startsWith('string.'))), 'String highlighting');
  registry.dispose();
  assert(diagnostics.message.length > 0);
  const completions = await until(async () => {
    const result = await vscode.commands.executeCommand('vscode.executeCompletionItemProvider', uri, new vscode.Position(2, 3));
    return result?.items.some(item => (typeof item.label === 'string' ? item.label : item.label.label) === 'greeting') && result;
  }, 'symbol completion');
  assert(completions.items.length > 0);
  const edits = await until(async () => {
    const result = await vscode.commands.executeCommand('vscode.executeFormatDocumentProvider', uri, { tabSize: 4, insertSpaces: true });
    return result?.length && result;
  }, 'formatting edits');
  const edit = new vscode.WorkspaceEdit();
  edit.set(uri, edits);
  assert(await vscode.workspace.applyEdit(edit));
  await document.save();
  assert(document.getText().includes('fn greeting('));
  const restarted = performance.now();
  await vscode.commands.executeCommand('tangi.restartServer');
  const replacement = new vscode.WorkspaceEdit();
  replacement.insert(uri, new vscode.Position(document.lineCount, 0), '\nconst afterRestart: number = "wrong"\n');
  assert(await vscode.workspace.applyEdit(replacement));
  await until(() => vscode.languages.getDiagnostics(uri).some(d => d.severity === vscode.DiagnosticSeverity.Error && d.range.start.line >= 4), 'fresh diagnostics after restart');
  const restartDiagnosticMs = Math.round(performance.now() - restarted);
  if (process.env.TANGI_SMOKE_CANDIDATE) {
    const valid = new vscode.WorkspaceEdit();
    valid.replace(uri, new vscode.Range(new vscode.Position(0, 0), document.positionAt(document.getText().length)), 'fn greeting(name: string): string { name }\n');
    assert(await vscode.workspace.applyEdit(valid));
    await vscode.commands.executeCommand('tangi.previewTypeScript', uri);
    const preview = vscode.workspace.textDocuments.find(doc => doc.uri.scheme === 'tangi-preview');
    assert(preview?.getText().includes('function greeting'), 'Unsaved source did not reach preview');
    const lenses = await vscode.commands.executeCommand('vscode.executeCodeLensProvider', uri);
    assert(lenses.some(lens => lens.command?.title.includes('Run')));
    assert(await document.save());
  }
  await checkWorkspace(process.env.TANGI_SMOKE_PROJECT);
  if (process.env.TANGI_SMOKE_CANDIDATE) await checkLinkedTasks(process.env.TANGI_SMOKE_PROJECT);
  if (process.env.TANGI_SMOKE_PINS) await checkPins(process.env.TANGI_SMOKE_PROJECT);
  if (extension.packageJSON.contributes.commands.some(command => command.command === 'tangi.testNearest'))
    await checkTasks(process.env.TANGI_SMOKE_PROJECT);
  fs.writeFileSync(process.env.TANGI_SMOKE_RESULT, JSON.stringify({ version: extension.packageJSON.version, language: document.languageId, firstDiagnosticMs, restartDiagnosticMs, diagnostics: true, completion: true, formatting: true, restart: true }));
};
