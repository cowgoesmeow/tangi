import * as vscode from "vscode";
import { join } from "node:path";

interface Issue { line: number; column: number; severity: string; message: string; code?: string }
interface Checker { check(source: string): Issue[]; format_document(source: string): string | undefined }

// Only extension resources and in-memory text cross this boundary. In particular,
// never ask for an owner root, mise configuration, workspace compiler or imports.
export function registerRestricted(context: vscode.ExtensionContext) {
  const { languages, workspace } = vscode;
  const checker: Checker = require(join(context.extensionPath, "out", "tangi_wasm.js"));
  const diagnostics = languages.createDiagnosticCollection("Tangi single file");
  const timers = new Map<string, ReturnType<typeof setTimeout>>();
  function cancel(doc: vscode.TextDocument) {
    const key = doc.uri.toString();
    clearTimeout(timers.get(key));
    timers.delete(key);
  }
  function schedule(doc: vscode.TextDocument) {
    if (doc.languageId !== "tangi" || workspace.isTrusted) return;
    cancel(doc);
    timers.set(doc.uri.toString(), setTimeout(() => {
      cancel(doc);
      if (doc.isClosed || workspace.isTrusted) return;
      const issues = checker.check(doc.getText());
      diagnostics.set(doc.uri, issues.map(issue => {
        const line = Math.max(0, Math.min(doc.lineCount - 1, issue.line - 1));
        const position = new vscode.Position(line, Math.max(0, issue.column - 1));
        const range = doc.getWordRangeAtPosition(position) ?? new vscode.Range(position, position);
        const item = new vscode.Diagnostic(range, issue.message,
          issue.severity === "Error" ? vscode.DiagnosticSeverity.Error : vscode.DiagnosticSeverity.Warning);
        item.source = "Tangi (single file)";
        item.code = issue.code;
        return item;
      }));
    }, 140));
  }
  workspace.textDocuments.forEach(schedule);
  return vscode.Disposable.from(diagnostics, workspace.onDidOpenTextDocument(schedule),
    workspace.onDidChangeTextDocument(event => schedule(event.document)),
    workspace.onDidCloseTextDocument(doc => { cancel(doc); diagnostics.delete(doc.uri); }),
    languages.registerDocumentFormattingEditProvider("tangi", {
      provideDocumentFormattingEdits(doc) {
        const text = doc.getText();
        const formatted = checker.format_document(text);
        return formatted === undefined || formatted === text ? [] :
          [vscode.TextEdit.replace(new vscode.Range(doc.positionAt(0), doc.positionAt(text.length)), formatted)];
      },
    }),
    languages.registerCompletionItemProvider("tangi", {
      provideCompletionItems(doc) {
        const items = new Map<string, vscode.CompletionItem>();
        for (const word of ["fn", "const", "export", "match", "type", "if", "else", "async", "await", "import", "test"])
          items.set(word, new vscode.CompletionItem(word, vscode.CompletionItemKind.Keyword));
        for (const [, kind, word] of doc.getText().matchAll(/^\s*(?:export\s+)?(?:async\s+)?(fn|type|const)\s+([A-Za-z_]\w*)/gm))
          items.set(word, new vscode.CompletionItem(word, kind === "fn" ? vscode.CompletionItemKind.Function :
            kind === "type" ? vscode.CompletionItemKind.Struct : vscode.CompletionItemKind.Constant));
        return [...items.values()];
      },
    }), { dispose() { for (const timer of timers.values()) clearTimeout(timer); timers.clear(); } });
}
