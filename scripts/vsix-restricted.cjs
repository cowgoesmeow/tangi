const assert = require('node:assert/strict');
const fs = require('node:fs');
const vscode = require('vscode');
exports.run = async () => {
  assert.equal(vscode.workspace.isTrusted, false);
  const doc = await vscode.workspace.openTextDocument(process.env.TANGI_SINGLE);
  await vscode.window.showTextDocument(doc);
  const deadline = Date.now() + 15000;
  while (!vscode.languages.getDiagnostics(doc.uri).some(d => d.source === 'Tangi (single file)' && d.severity === 0)) {
    if (Date.now() > deadline) throw Error('No isolated diagnostics');
    await new Promise(resolve => setTimeout(resolve, 100));
  }
  const edits = await vscode.commands.executeCommand('vscode.executeFormatDocumentProvider', doc.uri, { tabSize: 2, insertSpaces: true });
  const change = new vscode.WorkspaceEdit();
  change.set(doc.uri, edits);
  assert(await vscode.workspace.applyEdit(change));
  assert(doc.getText().includes('greeting(name: string)'), doc.getText());
  const completions = await vscode.commands.executeCommand('vscode.executeCompletionItemProvider', doc.uri, new vscode.Position(1, 0));
  assert(completions.items.some(item => item.label === 'greeting'));
  fs.writeFileSync(process.env.TANGI_RESULT, 'WASM diagnostics, local completion and formatting passed');
};
