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
  write('packages/math/package.json', '{"name":"@demo/math","exports":{".":{"floe":"./index.fl"}}}');
  const library = write('packages/math/index.fl', 'export fn read(): number { 42 }\n');
  write('packages/foreign/package.json', '{"name":"@demo/foreign","exports":{".":{"source":"./index.ts"}}}');
  write('packages/foreign/index.ts', 'export function echo(value: number): number { return value; }\n');
  fs.mkdirSync(path.join(project, 'node_modules/@demo'), { recursive: true });
  for (const name of ['math', 'foreign']) {
    fs.symlinkSync(path.join(project, 'packages', name), path.join(project, 'node_modules/@demo', name), 'dir');
  }
  const source = 'import { read } from "@demo/math"\nimport { echo } from "@demo/foreign"\nexport const answer = echo(read())\n';
  const uri = write('apps/web/main.fl', source);
  const doc = await vscode.workspace.openTextDocument(uri);
  await vscode.window.showTextDocument(doc);
  const at = doc.positionAt(source.lastIndexOf('read') + 1);
  await until(async () => {
    const locations = await vscode.commands.executeCommand('vscode.executeDefinitionProvider', uri, at);
    return locations?.some(loc => (loc.uri ?? loc.targetUri).fsPath === library.fsPath);
  }, 'workspace package definition');
  const rename = await vscode.commands.executeCommand('vscode.executeDocumentRenameProvider', uri, at, 'load');
  assert.equal(rename.get(library).length, 1);
  assert.equal(rename.get(uri).length, 2);
  const importError = () => vscode.languages.getDiagnostics(uri).some(d =>
    d.severity === vscode.DiagnosticSeverity.Error && d.range.start.line === 2);
  const dependency = await vscode.workspace.openTextDocument(library);
  const updateDependency = async text => {
    const change = new vscode.WorkspaceEdit();
    change.replace(library, dependency.lineAt(0).range, text);
    assert(await vscode.workspace.applyEdit(change));
    assert(await dependency.save());
  };
  await updateDependency('export fn read(): string { "changed" }');
  await until(importError, 'dependency mismatch in the open consumer');
  await updateDependency('export fn read(): number { 42 }');
  await until(() => !importError(), 'repaired dependency');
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
async function checkTasks(root) {
  const project = fs.mkdtempSync(path.join(root, 'tasks-'));
  fs.writeFileSync(path.join(project, 'package.json'), '{}');
  fs.mkdirSync(path.join(project, 'nested'));
  fs.writeFileSync(path.join(project, 'nested/tsconfig.json'), '{}');
  const uri = vscode.Uri.file(path.join(project, 'nested/main.fl'));
  fs.writeFileSync(uri.fsPath, 'const broken: number = "wrong"\ntest "checked" { assert broken == 1 }\n');
  const document = await vscode.workspace.openTextDocument(uri);
  const editor = await vscode.window.showTextDocument(document);
  for (const command of ['check', 'build', 'test']) {
    await vscode.commands.executeCommand(`floe.${command}`);
    const failures = vscode.languages.getDiagnostics(uri).filter(d => d.source === 'Floe tasks');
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
  await vscode.commands.executeCommand('floe.testNearest');
  const nearestFailures = vscode.languages.getDiagnostics(uri).filter(d =>
    d.source === 'Floe tasks' && d.severity === vscode.DiagnosticSeverity.Error);
  assert.equal(nearestFailures.length, 1, 'nearest did not execute exactly the selected failing test');
  assert.equal(nearestFailures[0].range.start.line, 2, 'nearest reported the sibling or no matching test');
  assert.equal(nearestFailures[0].range.start.character, 2, 'nearest lost the assertion column');
  assert(nearestFailures[0].message.includes('assertion failed'), 'nearest failed before executing the assertion');
  await vscode.commands.executeCommand('floe.test');
  const failures = vscode.languages.getDiagnostics(uri).filter(d =>
    d.source === 'Floe tasks' && d.severity === vscode.DiagnosticSeverity.Error);
  assert.deepEqual(failures.map(d => d.range.start.line).sort(), [2, 4],
    'full test run did not execute both failing tests');
  await replace('export const saved: number = 42\n');
  // A dirty buffer must not clear the previous task result or run the stale file.
  await vscode.commands.executeCommand('floe.check');
  assert(vscode.languages.getDiagnostics(uri).some(d => d.source === 'Floe tasks'),
    'dirty buffer task ignored the unsaved-input guard');
  await document.save();
  await vscode.commands.executeCommand('floe.check');
  assert.equal(vscode.languages.getDiagnostics(uri).filter(d => d.source === 'Floe tasks').length, 0);
  await vscode.commands.executeCommand('floe.build');
  assert(fs.existsSync(path.join(project, '.floe/nested/main.ts')),
    'build used nested tsconfig or VS Code workspace root instead of package root');
  if (process.env.PREVIOUS_FLOE) {
    const config = vscode.workspace.getConfiguration('floe');
    const previous = config.get('serverPath');
    try {
      await config.update('serverPath', process.env.PREVIOUS_FLOE, vscode.ConfigurationTarget.Global);
      fs.unlinkSync(path.join(project, '.floe/nested/main.ts'));
      await vscode.commands.executeCommand('floe.build');
      assert(fs.existsSync(path.join(project, '.floe/nested/main.ts')), 'older project compiler could not build');
    } finally {
      await config.update('serverPath', previous, vscode.ConfigurationTarget.Global);
    }
  }
}
exports.run = async function () {
  const extension = vscode.extensions.getExtension('cowgoesmoo.floe');
  assert(extension, 'Packaged extension installed');
  assert.equal(extension.packageJSON.version, process.env.FLOE_SMOKE_VERSION);
  assert(!extension.extensionPath.includes('driver'), 'Must test installed artifact');
  await extension.activate();
  if (process.env.FLOE_SMOKE_TASKS_ONLY) {
    await checkTasks(process.env.FLOE_SMOKE_PROJECT);
    fs.writeFileSync(process.env.FLOE_SMOKE_RESULT, JSON.stringify({ tasks: true }));
    return;
  }
  const uri = vscode.Uri.file(path.join(process.env.FLOE_SMOKE_PROJECT, 'main.fl'));
  const document = await vscode.workspace.openTextDocument(uri);
  await vscode.window.showTextDocument(document);
  assert.equal(document.languageId, 'floe');
  const grammar = JSON.parse(fs.readFileSync(path.join(extension.extensionPath, 'syntaxes/floe.tmLanguage.json'), 'utf8'));
  assert.equal(grammar.scopeName, 'source.floe');
  assert(grammar.patterns.length > 0);
  const textmate = require(path.join(process.env.FLOE_SMOKE_MODULES, 'vscode-textmate/release/main.js'));
  const oniguruma = require(path.join(process.env.FLOE_SMOKE_MODULES, 'vscode-oniguruma/release/main.js'));
  const wasm = fs.readFileSync(path.join(process.env.FLOE_SMOKE_MODULES, 'vscode-oniguruma/release/onig.wasm'));
  await oniguruma.loadWASM(wasm.buffer.slice(wasm.byteOffset, wasm.byteOffset + wasm.byteLength));
  const registry = new textmate.Registry({
    onigLib: Promise.resolve({ createOnigScanner: patterns => new oniguruma.OnigScanner(patterns), createOnigString: value => new oniguruma.OnigString(value) }),
    loadGrammar: async scope => scope === 'source.floe' ? grammar : null
  });
  const loaded = await registry.loadGrammar('source.floe');
  const tokens = loaded.tokenizeLine('fn greeting(name: string): string { "hello" }').tokens;
  assert(tokens.some(token => token.scopes.includes('storage.type.function.floe')), 'Function keyword highlighting');
  assert(tokens.some(token => token.scopes.some(scope => scope.startsWith('string.'))), 'String highlighting');
  registry.dispose();
  const diagnostics = await until(() => vscode.languages.getDiagnostics(uri).find(d => d.severity === vscode.DiagnosticSeverity.Error), 'type diagnostics');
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
  await vscode.commands.executeCommand('floe.restartServer');
  const replacement = new vscode.WorkspaceEdit();
  replacement.insert(uri, new vscode.Position(document.lineCount, 0), '\nconst afterRestart: number = "wrong"\n');
  assert(await vscode.workspace.applyEdit(replacement));
  await until(() => vscode.languages.getDiagnostics(uri).some(d => d.severity === vscode.DiagnosticSeverity.Error && d.range.start.line >= 4), 'fresh diagnostics after restart');
  await checkWorkspace(process.env.FLOE_SMOKE_PROJECT);
  if (extension.packageJSON.contributes.commands.some(command => command.command === 'floe.testNearest'))
    await checkTasks(process.env.FLOE_SMOKE_PROJECT);
  fs.writeFileSync(process.env.FLOE_SMOKE_RESULT, JSON.stringify({ version: extension.packageJSON.version, language: document.languageId, diagnostics: true, completion: true, formatting: true, restart: true }));
};
