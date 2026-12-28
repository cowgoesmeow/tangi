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

interface PendingAction {
  versions: Map<string, number>;
  edit?: vscode.WorkspaceEdit;
  command?: vscode.Command;
}
function unchanged(versions: Map<string, number>) {
  return [...versions].every(([uri, version]) =>
    vscode.workspace.textDocuments.find(document => document.uri.toString() === uri)?.version === version);
}
export async function applyCurrentAction(action: PendingAction) {
  if (!vscode.workspace.isTrusted || !unchanged(action.versions)) return;
  if (action.edit && !await vscode.workspace.applyEdit(action.edit)) return;
  if (action.command) await vscode.commands.executeCommand(action.command.command, ...(action.command.arguments ?? []));
}

export function projectMiddleware(
  owns: (uri: vscode.Uri) => boolean,
  formatter: (document: vscode.TextDocument) => vscode.DocumentFormattingEditProvider | undefined,
): Middleware {
  const actionVersions = new WeakMap<object, Map<string, number>>();
  const guarded = new WeakSet<object>();
  function guard(action: vscode.CodeAction | vscode.Command, versions: Map<string, number>) {
    if (guarded.has(action)) return;
    if ("command" in action && typeof action.command === "string") {
      const candidate = action as vscode.Command;
      const command = { ...candidate };
      candidate.command = "floe.applyCurrentAction";
      candidate.arguments = [{ versions, command }];
    } else {
      const candidate = action as vscode.CodeAction;
      if (!candidate.edit && !candidate.command) return;
      const pending: PendingAction = { versions, edit: candidate.edit, command: candidate.command };
      candidate.edit = undefined;
      candidate.command = { title: candidate.title, command: "floe.applyCurrentAction", arguments: [pending] };
    }
    guarded.add(action);
  }
  const middleware: Middleware = {
    // Server-requested dependency watchers can extend beyond this folder.
    // Only document features and published diagnostics need an exclusive owner.
    async provideDocumentFormattingEdits(document, options, token, next) {
      // VS Code picks just one formatter, possibly the enclosing folder's.
      if (!owns(document.uri))
        return formatter(document)?.provideDocumentFormattingEdits(document, options, token);
      const version = document.version;
      const edits = await next(document, options, token);
      if (owns(document.uri) && document.version === version && !token.isCancellationRequested) return edits;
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
        if (name === "resolveCodeAction" && args[0] && typeof args[0] === "object") {
          const previous = actionVersions.get(args[0]);
          if (previous && !unchanged(previous)) return;
          if (guarded.has(args[0])) return args[0];
        }
        let uri: vscode.Uri | undefined;
        for (const argument of args) {
          uri = resource(argument);
          if (uri) break;
        }
        if (uri && !owns(uri)) return;
        const versions = new Map(vscode.workspace.textDocuments.map(document => [document.uri.toString(), document.version]));
        const result: unknown = await next(...args);
        if (uri && versions.get(uri.toString()) !== vscode.workspace.textDocuments.find(document => document.uri.toString() === uri.toString())?.version) return;
        if (name === "provideCodeActions" && Array.isArray(result)) {
          if (!unchanged(versions)) return;
          for (const action of result) if (action && typeof action === "object") {
            actionVersions.set(action, versions);
            guard(action, versions);
          }
        }
        if (name === "resolveCodeAction" && result && typeof result === "object") {
          if (!unchanged(versions)) return;
          guard(result as vscode.CodeAction, versions);
        }
        if (!uri || owns(uri)) return result;
      };
    },
  });
}
