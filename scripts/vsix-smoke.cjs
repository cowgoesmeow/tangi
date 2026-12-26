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
exports.run = async function () {
  const extension = vscode.extensions.getExtension('cowgoesmeow.privfloe');
  assert(extension, 'Packaged extension installed');
  assert.equal(extension.packageJSON.version, process.env.FLOE_SMOKE_VERSION);
  assert(!extension.extensionPath.includes('driver'), 'Must test installed artifact');
  await extension.activate();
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
  fs.writeFileSync(process.env.FLOE_SMOKE_RESULT, JSON.stringify({ version: extension.packageJSON.version, language: document.languageId, diagnostics: true, completion: true, formatting: true, restart: true }));
};
