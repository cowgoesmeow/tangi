import * as vscode from "vscode";
import type { Middleware } from "vscode-languageclient/node";

// Document, synchronization event, hierarchy item, diagnostic URI, or a color
// presentation context. All document-bound client hooks carry one of these.
function resource(value: unknown): vscode.Uri | undefined {
  if (!value || typeof value !== "object") return;
  if ("uri" in value && value.uri instanceof vscode.Uri) return value.uri;
  if ("document" in value) return resource(value.document);
  if (value instanceof vscode.Uri) return value;
}

export function projectMiddleware(
  owns: (uri: vscode.Uri) => boolean,
  formatter: (document: vscode.TextDocument) => vscode.DocumentFormattingEditProvider | undefined,
): Middleware {
  const middleware: Middleware = {
    // Server-requested dependency watchers can extend beyond this folder.
    // Only document features and published diagnostics need an exclusive owner.
    async provideDocumentFormattingEdits(document, options, token, next) {
      // VS Code picks just one formatter, possibly the enclosing folder's.
      if (!owns(document.uri))
        return formatter(document)?.provideDocumentFormattingEdits(document, options, token);
      const edits = await next(document, options, token);
      if (owns(document.uri)) return edits;
    },
    handleDiagnostics(uri, diagnostics, next) {
      if (owns(uri)) next(uri, diagnostics);
    },
  };
  // Guard every document feature, including dynamically registered ones, with
  // the same rule rather than keeping a second list of supported LSP features.
  return new Proxy(middleware, {
    get(target, name, receiver) {
      if (typeof name !== "string" || name in target ||
        !/^(provide|prepare|resolve|did|will)/.test(name)) return Reflect.get(target, name, receiver);
      return async (...args: unknown[]) => {
        const next = args.pop();
        if (typeof next !== "function") return;
        let uri: vscode.Uri | undefined;
        for (const argument of args) {
          uri = resource(argument);
          if (uri) break;
        }
        if (uri && !owns(uri)) return;
        const result: unknown = await next(...args);
        if (!uri || owns(uri)) return result;
      };
    },
  });
}
