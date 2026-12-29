import * as vscode from "vscode";
import { execFile, type ChildProcess } from "node:child_process";
import { projectRoot } from "./tasks";
import { actionInputs, collectInputs } from "./inputs";
import { byteColumn, navigationLocations, testBlocks, utf16Column } from "./everyday-model";

type CompilerFor = (uri: vscode.Uri, root: string) => Promise<string>;

/** All execution uses the owning project's trusted compiler, never a shell. */
export function registerEveryday(context: vscode.ExtensionContext, compilerFor: CompilerFor) {
  const { workspace, window, commands, languages, tests } = vscode;
  let disposed = false, revision = 0;
  const children = new Set<ChildProcess>();
  const output = window.createOutputChannel("Tangi everyday");
  const previewChanges = new vscode.EventEmitter<vscode.Uri>();
  const previews = new Map<string, { source: vscode.Uri; inputs?: Awaited<ReturnType<typeof collectInputs>> }>();
  function refreshPreviews(changed?: vscode.Uri) {
    for (const [preview, { source, inputs }] of previews) {
      if (!changed || changed.toString() === source.toString() || inputs?.affects(changed.fsPath))
        previewChanges.fire(vscode.Uri.parse(preview));
    }
  }
  const controller = tests.createTestController("tangi", "Tangi");
  const generations = new Map<string, number>();
  const keep = (...items: vscode.Disposable[]) => context.subscriptions.push(...items);
  function trusted() {
    if (!workspace.isTrusted || disposed) throw new Error("Trust this workspace before running Tangi.");
  }
  function saved(document: vscode.TextDocument) {
    if (document.uri.scheme !== "file") throw new Error("Save this file to disk first.");
  }
  function clean(inputs: Awaited<ReturnType<typeof actionInputs>>) {
    if (workspace.textDocuments.some(document => document.isDirty &&
      (document.isUntitled || inputs.affects(document.uri.fsPath))))
      throw new Error("Save modified project buffers before running or navigating Tangi.");
  }
  function current(version: number, token?: vscode.CancellationToken) {
    return !disposed && workspace.isTrusted && revision === version && !token?.isCancellationRequested;
  }
  async function invoke(compiler: string, args: string[], cwd: string, token?: vscode.CancellationToken, stdin?: string) {
    trusted();
    if (token?.isCancellationRequested) throw new vscode.CancellationError();
    return new Promise<string>((resolve, reject) => {
      const child = execFile(compiler, args, { cwd, encoding: "utf8", maxBuffer: 16 * 1024 * 1024 }, (error, stdout, stderr) => {
        children.delete(child);
        cancellation?.dispose();
        if (token?.isCancellationRequested || disposed) reject(new vscode.CancellationError());
        else if (error) reject(new Error(stderr || error.message));
        else resolve(stdout);
      });
      children.add(child);
      const cancellation = token?.onCancellationRequested(() => child.kill());
      child.stdin?.on("error", () => { /* An early compiler exit is reported by execFile. */ });
      child.stdin?.end(stdin);
    });
  }
  function report(error: unknown) {
    if (!(error instanceof vscode.CancellationError)) void window.showErrorMessage(error instanceof Error ? error.message : String(error));
  }
  function command<Args extends unknown[]>(id: string, handler: (...args: Args) => Promise<unknown>) {
    keep(commands.registerCommand(id, async (...args: Args) => {
      try { trusted(); return await handler(...args); } catch (error) { report(error); }
    }));
  }
  function documentFor(uri?: vscode.Uri) {
    const document = uri ? workspace.openTextDocument(uri) : Promise.resolve(window.activeTextEditor?.document);
    return document.then(value => {
      if (!value || value.languageId !== "tangi") throw new Error("Open a Tangi file first.");
      saved(value);
      return value;
    });
  }
  async function snapshot(uri: vscode.Uri, navigation = false) {
    trusted();
    const version = revision;
    const root = await projectRoot(uri.fsPath);
    const inputs = await actionInputs(root, uri.fsPath, navigation);
    clean(inputs);
    const compiler = await compilerFor(uri, root);
    const valid = async () => current(version) && await inputs.current() && current(version);
    if (!await valid()) throw new vscode.CancellationError();
    clean(inputs); trusted();
    return { root, compiler, valid };
  }

  async function discover(document: vscode.TextDocument) {
    if (document.languageId !== "tangi" || document.uri.scheme !== "file" || disposed) return;
    const key = document.uri.toString();
    const generation = (generations.get(key) ?? 0) + 1;
    generations.set(key, generation);
    const file = controller.createTestItem(key, workspace.asRelativePath(document.uri), document.uri);
    try {
      for (const block of testBlocks(document.getText())) {
        const item = controller.createTestItem(`${key}#${block.offset}`, block.name, document.uri);
        const point = document.positionAt(block.offset);
        item.range = new vscode.Range(point, point);
        file.children.add(item);
      }
    } catch (error) { file.error = error instanceof Error ? error.message : String(error); }
    if (disposed || generations.get(key) !== generation) return;
    if (file.children.size || file.error) controller.items.add(file);
    else controller.items.delete(key);
  }
  async function scan() {
    const files = await workspace.findFiles("**/*.tg", "**/{node_modules,.git,.jj,.tangi,target,dist}/**");
    for (const uri of files) {
      if (disposed) return;
      try { await discover(await workspace.openTextDocument(uri)); }
      catch (error) { output.appendLine(`Cannot discover ${uri.fsPath}: ${String(error)}`); }
    }
  }
  controller.resolveHandler = async item => {
    if (item?.uri) await discover(await workspace.openTextDocument(item.uri));
    else await scan();
  };
  controller.refreshHandler = scan;
  async function runTests(request: vscode.TestRunRequest, token: vscode.CancellationToken) {
    const run = controller.createTestRun(request);
    const selected: vscode.TestItem[] = [];
    const excluded = new Set(request.exclude?.map(item => item.id));
    function visit(item: vscode.TestItem) {
      if (excluded.has(item.id)) return;
      if (item.children.size) item.children.forEach(visit);
      else if (item.parent && !item.error) selected.push(item);
    }
    if (request.include) request.include.forEach(visit); else controller.items.forEach(visit);
    selected.forEach(item => run.enqueued(item));
    try {
      for (const item of selected) {
        if (token.isCancellationRequested) { run.skipped(item); continue; }
        run.started(item);
        const start = Date.now();
        let valid: (() => Promise<boolean>) | undefined;
        const version = revision;
        try {
          if (controller.items.get(item.uri!.toString())?.children.get(item.id)?.label !== item.label)
            throw new Error("Test changed; refresh Test Explorer before running it.");
          const state = await snapshot(item.uri!);
          valid = state.valid;
          const stdout = await invoke(state.compiler, ["test", item.uri!.fsPath, `--filter=${item.label}`, "--exact"], state.root, token);
          if (!await state.valid() || token.isCancellationRequested) run.skipped(item);
          else { run.appendOutput(stdout.replace(/\r?\n/g, "\r\n"), undefined, item); run.passed(item, Date.now() - start); }
        } catch (error) {
          if (token.isCancellationRequested || !current(version) || (valid && !await valid()) || error instanceof vscode.CancellationError) run.skipped(item);
          else run.failed(item, new vscode.TestMessage(error instanceof Error ? error.message : String(error)), Date.now() - start);
        }
      }
    } finally { run.end(); }
  }
  keep(controller.createRunProfile("Run", vscode.TestRunProfileKind.Run, runTests, true));
  command("tangi.runFile", async (uri?: vscode.Uri) => {
    const document = await documentFor(uri);
    const state = await snapshot(document.uri);
    if (!await state.valid()) return;
    trusted();
    const task = new vscode.Task({ type: "tangi", action: "run", file: document.uri.fsPath },
      workspace.getWorkspaceFolder(document.uri) ?? vscode.TaskScope.Workspace,
      `Run ${workspace.asRelativePath(document.uri)}`, "Tangi",
      new vscode.ProcessExecution(state.compiler, ["run", document.uri.fsPath], { cwd: state.root }));
    await vscode.tasks.executeTask(task);
  });
  command("tangi.runTest", async (uri: vscode.Uri, offset: number, version: number) => {
    const document = await documentFor(uri);
    if (document.version !== version) throw new Error("Test changed; refresh the CodeLens before running it.");
    await discover(document);
    const file = controller.items.get(uri.toString());
    if (file?.error) throw new Error(String(file.error));
    const item = file?.children.get(`${uri.toString()}#${offset}`);
    if (!item) throw new Error("Test changed; refresh the CodeLens before running it.");
    const cancellation = new vscode.CancellationTokenSource();
    try { await runTests(new vscode.TestRunRequest([item]), cancellation.token); }
    finally { cancellation.dispose(); }
  });
  keep(languages.registerCodeLensProvider({ language: "tangi", scheme: "file" }, {
    provideCodeLenses(document) {
      if (!workspace.isTrusted || !workspace.getConfiguration("tangi", document.uri).get("codeLens.enabled", true)) return [];
      const start = new vscode.Position(0, 0);
      const lenses = [new vscode.CodeLens(new vscode.Range(start, start), { title: "Run", command: "tangi.runFile", arguments: [document.uri] })];
      try {
        for (const block of testBlocks(document.getText())) {
          const point = document.positionAt(block.offset);
          lenses.push(new vscode.CodeLens(new vscode.Range(point, point), { title: "Test", command: "tangi.runTest", arguments: [document.uri, block.offset, document.version] }));
        }
      } catch { /* Test Explorer displays invalid or duplicate test names. */ }
      return lenses;
    },
  }));

  keep(workspace.registerTextDocumentContentProvider("tangi-preview", {
    onDidChange: previewChanges.event,
    async provideTextDocumentContent(uri, token) {
      trusted();
      const entry = previews.get(uri.toString());
      if (!entry) throw new Error("Reopen the Tangi preview from its source file.");
      const { source } = entry;
      const document = await documentFor(source);
      const version = revision, documentVersion = document.version;
      const root = await projectRoot(source.fsPath);
      const inputs = await collectInputs(root);
      entry.inputs = inputs;
      const compiler = await compilerFor(source, root);
      if (!current(version, token)) throw new vscode.CancellationError();
      const text = await invoke(compiler, ["preview", source.fsPath], root, token, document.getText());
      if (!current(version, token) || !await inputs.current() || !current(version, token) ||
        document.version !== documentVersion || document.isClosed) throw new vscode.CancellationError();
      return text;
    },
  }));
  command("tangi.previewTypeScript", async (uri?: vscode.Uri) => {
    const document = await documentFor(uri);
    const preview = vscode.Uri.from({ scheme: "tangi-preview", path: `${document.uri.path}.ts`, query: document.uri.toString() });
    previews.set(preview.toString(), { source: document.uri });
    const result = await workspace.openTextDocument(preview);
    await languages.setTextDocumentLanguage(result, "typescript");
    await window.showTextDocument(result, { viewColumn: vscode.ViewColumn.Beside, preview: true, preserveFocus: true });
  });

  async function navigate(kind: "definition" | "references", document: vscode.TextDocument, position: vscode.Position, token: vscode.CancellationToken) {
    if (!workspace.isTrusted || document.uri.scheme !== "file" || !workspace.getConfiguration("tangi", document.uri).get("navigation.enabled", true)) return [];
    try {
      if (document.languageId !== "tangi") {
        const folder = workspace.getWorkspaceFolder(document.uri);
        if (!folder || !(await workspace.findFiles(new vscode.RelativePattern(folder, "**/*.tg"), "**/{node_modules,.git,dist,.tangi}/**", 1, token)).length) return [];
      }
      const state = await snapshot(document.uri, true);
      const json = await invoke(state.compiler, ["navigate", kind, document.uri.fsPath, String(position.line + 1),
        String(byteColumn(document.lineAt(position.line).text, position.character))], state.root, token);
      if (!await state.valid() || token.isCancellationRequested) return [];
      const locations = navigationLocations(json).filter(location => document.languageId === "tangi" || location.path.endsWith(".tg"));
      return locations.map(location => {
        const column = utf16Column(location.text, location.column);
        const point = new vscode.Position(location.row - 1, column);
        return new vscode.Location(vscode.Uri.file(location.path), new vscode.Range(point, point));
      });
    } catch (error) {
      // A TypeScript request may be wholly unrelated to Tangi. Never replace or
      // interfere with its built-in provider, or surface an error for that case.
      if (document.languageId === "tangi" && !(error instanceof vscode.CancellationError)) output.appendLine(String(error));
      return [];
    }
  }
  keep(languages.registerDefinitionProvider([
    { language: "tangi", scheme: "file" }, { language: "typescript", scheme: "file" }, { language: "typescriptreact", scheme: "file" },
  ], { provideDefinition: (document, position, token) => navigate("definition", document, position, token) }));
  keep(languages.registerReferenceProvider({ language: "tangi", scheme: "file" }, {
    async provideReferences(document, position, options, token) {
      const locations = await navigate("references", document, position, token);
      return options.includeDeclaration ? locations : locations.filter(location => location.uri.toString() !== document.uri.toString() || location.range.start.line !== position.line);
    },
  }));
  const watcher = workspace.createFileSystemWatcher("**/{*.tg,*.ts,*.tsx,*.mts,*.cts,*.js,*.jsx,*.cjs,*.mjs,*.json,*.jsonc,*.toml,.tool-versions}");
  function changed(uri: vscode.Uri) {
    refreshPreviews(uri);
    if (uri.path.endsWith(".tg") && controller.items.get(uri.toString()))
      void workspace.openTextDocument(uri).then(discover, report);
  }
  keep(output, previewChanges, controller, watcher,
    watcher.onDidCreate(changed), watcher.onDidChange(changed), watcher.onDidDelete(refreshPreviews),
    watcher.onDidDelete(uri => { if (uri.path.endsWith(".tg")) { generations.delete(uri.toString()); controller.items.delete(uri.toString()); } }),
    workspace.onDidChangeTextDocument(event => {
      revision++;
      void discover(event.document);
      if (event.document.uri.scheme === "file" && event.document.languageId === "tangi") refreshPreviews(event.document.uri);
    }),
    workspace.onDidCloseTextDocument(doc => { revision++; previews.delete(doc.uri.toString()); }),
    workspace.onDidChangeConfiguration(event => { if (event.affectsConfiguration("tangi")) { revision++; refreshPreviews(); } }),
    workspace.onDidChangeWorkspaceFolders(() => { revision++; controller.items.replace([]); void scan(); }),
    { dispose() { disposed = true; revision++; for (const child of children) child.kill(); previews.clear(); } });
  for (const doc of workspace.textDocuments) void discover(doc);
}
