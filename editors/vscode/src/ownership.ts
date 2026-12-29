import * as vscode from "vscode";
import type { Middleware } from "vscode-languageclient/node";

function resource(value: unknown): vscode.Uri | undefined {
  if (!value || typeof value !== "object") return;
  if ("uri" in value && value.uri instanceof vscode.Uri) return value.uri;
  if ("document" in value) return resource(value.document);
  if (value instanceof vscode.Uri) return value;
}
interface DocumentVersion { document: vscode.TextDocument; version: number }
interface PendingAction {
  versions: Map<string, DocumentVersion>;
  edit?: vscode.WorkspaceEdit;
  command?: vscode.Command;
}
function unchanged(versions: Map<string, DocumentVersion>) {
  return [...versions.values()].every(({ document, version }) => !document.isClosed && document.version === version);
}
export async function applyCurrentAction(action: PendingAction) {
  if (!vscode.workspace.isTrusted || !unchanged(action.versions)) return;
  if (action.edit && !await vscode.workspace.applyEdit(action.edit)) return;
  if (action.command) await vscode.commands.executeCommand(action.command.command, ...(action.command.arguments ?? []));
}

export function projectMiddleware(
  owns: (uri: vscode.Uri) => boolean,
  formatter: (document: vscode.TextDocument) => vscode.DocumentFormattingEditProvider | undefined,
  synchronizes = owns,
): Middleware {
  const actionVersions = new WeakMap<object, Map<string, DocumentVersion>>();
  const guarded = new WeakSet<object>();
  async function guard(action: vscode.CodeAction | vscode.Command, origin: Map<string, DocumentVersion>) {
    if (guarded.has(action)) return;
    const versions = new Map(origin);
    if ("command" in action && typeof action.command === "string") {
      const candidate = action as vscode.Command;
      const command = { ...candidate };
      candidate.command = "tangi.applyCurrentAction";
      candidate.arguments = [{ versions, command }];
    } else {
      const candidate = action as vscode.CodeAction;
      if (!candidate.edit && !candidate.command) { actionVersions.set(action, versions); return; }
      for (const [uri] of candidate.edit?.entries() ?? []) {
        if (versions.has(uri.toString())) continue;
        const document = await vscode.workspace.openTextDocument(uri);
        versions.set(uri.toString(), { document, version: document.version });
      }
      const pending: PendingAction = { versions, edit: candidate.edit, command: candidate.command };
      candidate.edit = undefined;
      candidate.command = { title: candidate.title, command: "tangi.applyCurrentAction", arguments: [pending] };
    }
    actionVersions.set(action, versions);
    guarded.add(action);
  }
  const middleware: Middleware = {
    async provideDocumentFormattingEdits(document, options, token, next) {
      if (!owns(document.uri))
        return formatter(document)?.provideDocumentFormattingEdits(document, options, token);
      const version = document.version;
      const edits = await next(document, options, token);
      if (owns(document.uri) && !document.isClosed && document.version === version && !token.isCancellationRequested) return edits;
    },
    handleDiagnostics(uri, diagnostics, next) {
      if (owns(uri)) next(uri, diagnostics);
    },
  };
  return new Proxy(middleware, {
    get(target, name, receiver) {
      if (typeof name !== "string" || name in target ||
        !/^(provide|prepare|resolve|did|will)/.test(name)) return Reflect.get(target, name, receiver);
      return async (...args: unknown[]) => {
        const next = args.pop();
        if (typeof next !== "function") return;
        let origin: Map<string, DocumentVersion> | undefined;
        if (name === "resolveCodeAction" && args[0] && typeof args[0] === "object") {
          origin = actionVersions.get(args[0]);
          if (origin && !unchanged(origin)) return;
          if (guarded.has(args[0])) return args[0];
        }
        let uri: vscode.Uri | undefined;
        for (const argument of args) { uri = resource(argument); if (uri) break; }
        // Sharing text overlays does not confer feature/diagnostic ownership.
        if (/^did(Open|Change|Close|Save)$/.test(name)) {
          if (!uri || synchronizes(uri)) return next(...args);
          return;
        }
        if (uri && !owns(uri)) return;
        const document = args.find((value): value is vscode.TextDocument =>
          !!value && typeof value === "object" && "version" in value && "uri" in value) ??
          (uri ? vscode.workspace.textDocuments.find(document => document.uri.toString() === uri!.toString()) : undefined);
        const version = document?.version;
        if (name === "provideCodeActions" && document)
          origin = new Map([[document.uri.toString(), { document, version: document.version }]]);
        const result: unknown = await next(...args);
        if (document && (document.isClosed || document.version !== version)) return;
        if (origin && !unchanged(origin)) return;
        if (name === "provideCodeActions" && Array.isArray(result)) {
          for (const action of result) if (action && typeof action === "object") await guard(action, origin ?? new Map());
          if (origin && !unchanged(origin)) return;
        }
        if (name === "resolveCodeAction" && result && typeof result === "object") {
          await guard(result as vscode.CodeAction, origin ?? new Map());
          if (origin && !unchanged(origin)) return;
        }
        if (!uri || owns(uri)) return result;
      };
    },
  });
}
