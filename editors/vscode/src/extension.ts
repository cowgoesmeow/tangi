import { join, resolve } from "node:path";
import { readFile } from "node:fs/promises";
import * as vscode from "vscode";
import { LanguageClient, State } from "vscode-languageclient/node";
import { discover, type Compiler } from "./discovery";
import { bundledVersion, cachedCompiler, installCompiler, releases } from "./install";
import { contains, diagnostics, nearestTest, projectRoot, run } from "./tasks";
import { projectMiddleware, applyCurrentAction } from "./ownership";
import { ownerRoot, collectInputs } from "./inputs";
import { registerEveryday } from "./everyday";
import { registerRestricted } from "./restricted";
import { Updates } from "./updates";
import { compare, type Manifest } from "./manifest";

const docs = "https://tangi.cowgoesmoo.org";
const { window, workspace, commands } = vscode;

async function createProject(compiler: Compiler) {
  const template = await window.showQuickPick(["standalone", "library", "react", "tanstack"], {
    title: "Tangi: Create Project",
    placeHolder: "Choose a starter. Web templates install dependencies with Bun.",
  });
  if (!template) return;
  const parent = await window.showOpenDialog({
    canSelectFiles: false,
    canSelectFolders: true,
    openLabel: "Select parent folder",
  });
  if (!parent?.length) return;
  const name = await window.showInputBox({
    title: "New Tangi project",
    prompt: "New folder name",
    value: "my-tangi-app",
    validateInput: async (value) => {
      if (!/^[a-z0-9][a-z0-9_-]*$/.test(value))
        return "Use lowercase letters, digits, hyphens or underscores. Start with a letter or digit.";
      try {
        await workspace.fs.stat(vscode.Uri.joinPath(parent[0], value));
        return "Choose a new folder name.";
      } catch (error) {
        if (error instanceof vscode.FileSystemError && error.code === "FileNotFound") return;
        return String(error);
      }
    },
  });
  if (!name) return;
  const cwd = parent[0].fsPath;
  await window.withProgress(
    { location: vscode.ProgressLocation.Notification, title: `Creating ${name}…` },
    () =>
      run(compiler.path, ["init", name, "--template", template], {
        cwd,
        timeout: 180000,
        windowsHide: true,
      }),
  );
  const action = await window.showInformationMessage(
    `Created ${name}. Use Bun for project dependencies and scripts.`,
    "Open project",
  );
  if (action)
    await commands.executeCommand("vscode.openFolder", vscode.Uri.file(join(cwd, name)), true);
}

let shutdown: (() => Promise<void>) | undefined;
type StartMode = "discover" | "install" | "update" | "project";
interface ProjectClient {
  restart(mode?: StartMode): Promise<void>;
  upgrade(manifest: Manifest): Promise<void>;
  readonly compiler: Compiler | undefined;
  readonly client: LanguageClient | undefined;
  readonly state: string;
  readonly busy: Promise<void>;
  refresh(): void;
  refreshInputs(path?: string): void;
  dispose(): Promise<void>;
}

export async function activate(context: vscode.ExtensionContext) {
  const storage = context.globalStorageUri.fsPath;
  const updates = new Updates(context.globalState);
  if (Object.keys(releases).length) {
    await updates.remember(await readFile(join(context.extensionPath, "manifest.json"), "utf8"), bundledVersion);
  }
  const preferred = "managed:" + bundledVersion.split(".", 2).join(".");
  function managedVersion() {
    const active = context.globalState.get<string>(preferred);
    return active && compare(active, bundledVersion) > 0 && updates.saved(active) ? active : bundledVersion;
  }
  async function checkUpdates(manual: boolean, selected: ProjectClient) {
    const config = workspace.getConfiguration("tangi");
    if (!manual && !config.get("compiler.checkForUpdates", true)) return;
    const latest = await updates.check(manual);
    if (!latest || closing) return;
    const compiler = selected.compiler;
    if (!compiler || compare(latest.version, compiler.version) <= 0) {
      if (manual) await window.showInformationMessage("Latest stable Tangi: " + latest.version);
      return;
    }
    const patch = latest.version.split(".", 2).join(".") === bundledVersion.split(".", 2).join(".");
    const managed = compiler.source === "Managed" && compiler.version === managedVersion();
    if (patch && managed && !manual && config.get<string>("compiler.autoUpdate", "patch") === "patch" &&
      config.get<string>("compiler.autoInstall", "always") === "always") return selected.upgrade(latest);
    const action = await window.showInformationMessage("Tangi " + latest.version + " is available. You use " + compiler.source + " " + compiler.version + ".",
      ...(managed ? ["Upgrade"] : []), "Release notes", "Later");
    if (action === "Release notes") await showRelease(latest.version);
    if (action === "Upgrade" && selected.compiler === compiler) {
      if (patch) await selected.upgrade(latest);
      else await pinVersion(latest.version);
    }
  }
  function showRelease(version: string) {
    return vscode.env.openExternal(vscode.Uri.parse("https://github.com/cowgoesmeow/tangi/releases/tag/v" + version));
  }
  async function pinVersion(version: string) {
    const folder = activeFolder();
    if (!folder) throw Error("Open a workspace folder to pin its compiler.");
    const config = workspace.getConfiguration("tangi", folder.uri);
    if (await window.showWarningMessage("Set this folder’s Tangi compiler version to " + version + "? This does not change mise.", { modal: true }, "Pin version") === "Pin version")
      await config.update("compiler.version", version, vscode.ConfigurationTarget.WorkspaceFolder);
  }
  const status = window.createStatusBarItem(vscode.StatusBarAlignment.Left, 5);
  status.name = "Tangi compiler";
  status.command = "tangi.compilerMenu";
  context.subscriptions.push(status);
  context.subscriptions.push(commands.registerCommand("tangi.applyCurrentAction", applyCurrentAction));
  function activeFolder() {
    const document = window.activeTextEditor?.document;
    return document ? workspace.getWorkspaceFolder(document.uri) : workspace.workspaceFolders?.[0];
  }
  function report(error: unknown) {
    const message = error instanceof Error ? error.message : String(error);
    void window
      .showErrorMessage(`Tangi: ${message}`, "Select compiler", "Installation guide")
      .then(handleAction);
  }
  async function handleAction(action: string | undefined) {
    if (action === "Installation guide")
      return vscode.env.openExternal(vscode.Uri.parse(`${docs}/projects/editor/`));
    if (action === "Select compiler") return commands.executeCommand("tangi.selectCompiler");
    if (action === "Install compiler") return commands.executeCommand("tangi.installCompiler");
  }
  let closing = false;
  const projects = new Map<string, ProjectClient>();
  const disposals = new Set<Promise<void>>();
  function disposeProject(value: ProjectClient) {
    const pending = value.dispose();
    disposals.add(pending);
    void pending.then(() => disposals.delete(pending), () => disposals.delete(pending));
  }
  function owner(uri: vscode.Uri) {
    const root = ownerRoot(uri.fsPath);
    return { uri: vscode.Uri.file(root), name: root.split(/[\\/]/).pop() ?? root, index: 0 };
  }
  function project(folder = window.activeTextEditor ? owner(window.activeTextEditor.document.uri) : activeFolder()) {
    const key = folder?.uri.toString() ?? "";
    let value = projects.get(key);
    if (!value) {
      value = newProject(folder);
      projects.set(key, value);
    }
    return value;
  }
  async function projectCompiler(uri: vscode.Uri, root: string) {
    const owning = project(owner(uri));
    if (owning.state === "Not started") await owning.restart();
    await owning.busy;
    const config = workspace.getConfiguration("tangi", uri);
    const requested = config.get<string>("compiler.version", "bundled");
    const version = requested === "bundled" ? owning.compiler?.source === "Managed" ? owning.compiler.version : managedVersion() : requested;
    let selected = await discover({
      cwd: root, version, exact: requested !== "bundled",
      serverPath: config.get("serverPath", ""), useMise: config.get("compiler.useMise", true),
      cached: () => cachedCompiler(storage, version, updates.saved(version)),
    });
    // Keep an unchanged server alive; pin changes restart only this owner.
    if (selected && (owning.compiler?.path !== selected.path || owning.compiler?.version !== selected.version)) {
      await owning.restart();
      selected = owning.compiler;
    }
    if (!selected) throw new Error("No matching project compiler. Install or select a compiler first.");
    return selected;
  }
  function trustedFeatures() {
    registerEveryday(context, async (uri, root) => (await projectCompiler(uri, root)).path);
  }
  const restricted = workspace.isTrusted ? undefined : registerRestricted(context);
  if (restricted) context.subscriptions.push(restricted);
  else trustedFeatures();
  function restart(mode: "discover" | "install" | "update" | "project" = "discover") {
    return project().restart(mode);
  }
  shutdown = async () => {
    closing = true;
    await Promise.all([...disposals, ...[...projects.values()].map(value => value.dispose())]);
    projects.clear();
  };
  function newProject(folder: vscode.WorkspaceFolder | undefined) {
  let compiler: Compiler | undefined;
  let client: LanguageClient | undefined;
  let watcher: vscode.FileSystemWatcher | undefined;
  let refreshInputs: ((path?: string) => void) | undefined;
  let inputTimer: ReturnType<typeof setTimeout> | undefined;
  let disposed = false;
  let state = "Not started";
  let busy = Promise.resolve();

  function update(message: string) {
    state = message;
    if (disposed || (window.activeTextEditor ? owner(window.activeTextEditor.document.uri).uri.toString() : activeFolder()?.uri.toString()) !== folder?.uri.toString()) return;
    status.text = compiler ? `Tangi ${compiler.version.split("-")[0]}` : `Tangi: ${message}`;
    status.tooltip = compiler
      ? `${compiler.version} · ${compiler.source}\n${compiler.path}\nLanguage server: ${state}`
      : `Tangi: ${state}`;
    status.backgroundColor =
      message === "Failed" ? new vscode.ThemeColor("statusBarItem.errorBackground") : undefined;
  }
  async function stop() {
    const previous = client;
    client = undefined;
    clearTimeout(inputTimer);
    refreshInputs = undefined;
    compiler = undefined;
    watcher?.dispose();
    watcher = undefined;
    await previous?.dispose();
  }

  async function start(mode: StartMode, candidate?: Manifest) {
    if (closing || disposed) return;
    await stop();
    if (!workspace.isTrusted) return update("Restricted mode");
    const config = workspace.getConfiguration("tangi", folder?.uri);
    const requested = config.get<string>("compiler.version", "bundled");
    const exact = requested !== "bundled";
    const version = exact ? requested : candidate?.version ?? managedVersion();
    const known = () => version === bundledVersion ? undefined : updates.saved(version);
    const policy = config.get<string>("compiler.autoInstall", "always");
    const download = () =>
      window.withProgress(
        {
          location: vscode.ProgressLocation.Notification,
          title: `Downloading and verifying Tangi ${version}…`,
        },
        async () => installCompiler(storage, version, version === bundledVersion ? undefined : await updates.pinned(version)),
      );
    update("Finding compiler…");
    if (mode === "install" || mode === "update") {
      const existing = mode === "update" && (await cachedCompiler(storage, version, known()));
      if (!existing) await download();
      void window.showInformationMessage(
        `Managed Tangi ${version} ${existing ? "is already current" : "installed"}. Project pins and configured compilers still take priority.`,
      );
    }
    compiler = await discover({
      cwd: folder?.uri.fsPath,
      version,
      exact,
      serverPath: config.get("serverPath", ""),
      useMise: config.get("compiler.useMise", true),
      cached: () => cachedCompiler(storage, version, known()),
    });
    if (!compiler && mode === "project" && policy !== "always") {
      const action = await window.showInformationMessage(
        `Creating a project requires Tangi ${version}.`,
        { modal: true },
        "Install compiler",
        "Select compiler",
        "Installation guide",
      );
      if (action !== "Install compiler") {
        update("No compiler");
        await handleAction(action);
        return;
      }
    }
    if (!compiler && (mode === "project" || policy === "always")) {
      compiler = { path: await download(), source: "Managed", version };
    }
    if (!compiler) {
      update("No compiler");
      if (policy !== "never") {
        void window
          .showInformationMessage(
            `Tangi compiler not found. Install ${version} for diagnostics, completions and formatting?`,
            "Install compiler",
            "Select compiler",
            "Installation guide",
          )
          .then(handleAction);
      }
      return;
    }
    if (closing || disposed) return;
    if (compiler.version.split(".", 2).join(".") !== bundledVersion.split(".", 2).join(".")) {
      void window.showWarningMessage(
        `Using ${compiler.source} Tangi ${compiler.version}. This extension targets ${bundledVersion}; some features may differ.`,
      );
    }
    const discoverInputs = () => folder && collectInputs(folder.uri.fsPath, new Map(
      workspace.textDocuments.filter(doc => doc.languageId === "tangi" && doc.isDirty && !doc.isClosed)
        .map(doc => [doc.uri.fsPath, doc.getText()] as const),
    ));
    let inputs = await discoverInputs();
    if (closing || disposed) return;
    const synchronizationRoot = folder && workspace.getWorkspaceFolder(folder.uri)?.uri.fsPath;
    const local = (uri: vscode.Uri) => owner(uri).uri.toString() === folder?.uri.toString() ||
      (synchronizationRoot !== undefined && contains(synchronizationRoot, uri.fsPath));
    update("Starting…");
    watcher = workspace.createFileSystemWatcher(
      folder ? new vscode.RelativePattern(folder, "**/*.{tg,json,jsonc}") : "**/*.{tg,json,jsonc}",
    );
    const server: LanguageClient = new LanguageClient(
      `tangi:${folder?.uri.toString() ?? "standalone"}`,
      `Tangi Language Server${folder ? ` (${folder.name})` : ""}`,
      {
        command: compiler.path,
        args: ["lsp"],
        options: { cwd: folder?.uri.fsPath },
      },
      {
        documentSelector: [
          {
            scheme: "file",
            language: "tangi",
            // Select all Tangi overlays; middleware retains exclusive feature
            // ownership while sharing linked/workspace text with consumers.
          },
        ],
        workspaceFolder: folder,
        middleware: projectMiddleware(
          uri => !closing && !disposed &&
            owner(uri).uri.toString() === folder?.uri.toString(),
          document => {
            const selected = projects.get(owner(document.uri).uri.toString())?.client;
            if (!closing && selected && selected !== server)
              return selected.getFeature("textDocument/formatting").getProvider(document);
          },
          uri => !closing && !disposed && (
            local(uri) ||
            inputs?.has(uri.fsPath) === true),
        ),
        synchronize: { fileEvents: watcher },
      },
    );
    client = server;
    server.onDidChangeState(({ newState }) => {
      if (server === client)
        update(
          newState === State.Running
            ? "Running"
            : newState === State.Starting
              ? "Starting…"
              : "Stopped",
        );
    });
    await server.start();
    if (server !== client || disposed || closing) return;
    let generation = 0;
    refreshInputs = path => {
      if (!folder || (path && !inputs?.affects(path))) return;
      const external = () => workspace.textDocuments.filter(doc => doc.languageId === "tangi" &&
        doc.uri.scheme === "file" && !doc.isClosed && !local(doc.uri));
      if (!external().length) return;
      const revision = ++generation;
      clearTimeout(inputTimer);
      inputTimer = setTimeout(() => {
        void discoverInputs()?.then(async next => {
          if (revision !== generation || server !== client || disposed || closing) return;
          const previous = inputs;
          inputs = next;
          // The client has already seen these editor documents. Replay only
          // membership changes, without transferring any feature ownership.
          const notifications = [];
          for (const doc of external()) {
            if (previous?.has(doc.uri.fsPath) === next.has(doc.uri.fsPath)) continue;
            notifications.push(next.has(doc.uri.fsPath)
              ? server.sendNotification("textDocument/didOpen", server.code2ProtocolConverter.asOpenTextDocumentParams(doc))
              : server.sendNotification("textDocument/didClose", server.code2ProtocolConverter.asCloseTextDocumentParams(doc)));
          }
          await Promise.all(notifications);
        }).catch(report);
      }, 100);
    };
    const refresh = () => refreshInputs?.();
    watcher.onDidCreate(refresh);
    watcher.onDidChange(refresh);
    watcher.onDidDelete(refresh);
    refresh();
    if (!candidate && !exact && compiler.source === "Managed" && mode === "discover") {
      void checkUpdates(false, project(folder)).catch(error => taskOutput.appendLine(String(error)));
    }
  }
  function restart(mode: "discover" | "install" | "update" | "project" = "discover") {
    busy = busy
      .then(() => start(mode))
      .catch((error) => {
        if (disposed || closing) return;
        update("Failed");
        report(error);
      });
    return busy;
  }
  return {
    restart,
    upgrade(candidate: Manifest) {
      busy = busy.then(async () => {
        if (disposed || closing || compiler?.source !== "Managed" ||
            workspace.getConfiguration("tangi", folder?.uri).get("compiler.version", "bundled") !== "bundled") return;
        await installCompiler(storage, candidate.version, candidate);
        try {
          await start("discover", candidate);
          if (!disposed && !closing && compiler?.source === "Managed" && compiler.version === candidate.version && client?.state === State.Running)
            await context.globalState.update(preferred, candidate.version);
        } catch (error) {
          await start("discover");
          throw error;
        }
      }).catch(report);
      return busy;
    },
    get compiler() { return compiler; },
    get client() { return disposed ? undefined : client; },
    get state() { return state; },
    get busy() { return busy; },
    refresh() { update(state); },
    refreshInputs(path?: string) { refreshInputs?.(path); },
    async dispose() {
      disposed = true;
      await Promise.all([stop(), busy]);
      await stop();
    },
  };
  }
  function command(id: string, handler: (resource?: string) => PromiseLike<unknown>, trusted = true) {
    context.subscriptions.push(
      commands.registerCommand(`tangi.${id}`, async (resource?: string) => {
        if (trusted && !workspace.isTrusted)
          return window.showWarningMessage("Trust this workspace before running Tangi.");
        try {
          await handler(resource);
        } catch (error) {
          report(error);
        }
      }),
    );
  }
  const taskDiagnostics = vscode.languages.createDiagnosticCollection("Tangi tasks");
  const taskOutput = window.createOutputChannel("Tangi tasks");
  context.subscriptions.push(taskDiagnostics, taskOutput);
  let taskChanges: Set<string> | undefined;
  let automaticBuilds = Promise.resolve();
  context.subscriptions.push(
    workspace.onDidSaveTextDocument(document => {
      if (!workspace.isTrusted || document.languageId !== "tangi" || document.uri.scheme !== "file" ||
        workspace.getConfiguration("tangi", document.uri).get<boolean>("build.auto", false) !== true) return;
      const uri = document.uri.toString();
      automaticBuilds = automaticBuilds.then(async () => {
        if (closing || !workspace.isTrusted ||
          workspace.getConfiguration("tangi", document.uri).get<boolean>("build.auto", false) !== true) return;
        await task("build", false, uri, true);
      }).catch(report);
    }),
    workspace.onDidChangeTextDocument(event => {
      taskChanges?.add(event.document.uri.fsPath);
      for (const value of projects.values()) value.refreshInputs(event.document.uri.fsPath);
    }),
    workspace.onDidOpenTextDocument(document => {
      if (document.languageId === "tangi") for (const value of projects.values()) value.refreshInputs();
    }),
    workspace.onDidCloseTextDocument(document => {
      taskChanges?.add(document.uri.fsPath);
      for (const value of projects.values()) value.refreshInputs(document.uri.fsPath);
      if (!workspace.isTrusted || document.languageId !== "tangi" || document.uri.scheme !== "file") return;
      const key = owner(document.uri).uri.toString();
      if (workspace.textDocuments.some(candidate => candidate.languageId === "tangi" &&
        !candidate.isClosed && candidate.uri.toString() !== document.uri.toString() &&
        owner(candidate.uri).uri.toString() === key)) return;
      const removed = projects.get(key);
      projects.delete(key);
      if (removed) disposeProject(removed);
    }),
  );
  async function task(kind: "check" | "build" | "test", nearest = false, resource?: string, automatic = false) {
    const changes = taskChanges = new Set<string>();
    try {
      await runTask(kind, nearest, changes, resource, automatic);
    } finally {
      if (changes === taskChanges) taskChanges = undefined;
    }
  }
  async function runTask(kind: "check" | "build" | "test", nearest: boolean, changes: Set<string>, resource?: string, automatic = false) {
    const versions = new Map(workspace.textDocuments.map(document => [document.uri.toString(), document.version]));
    function current() {
      if (changes !== taskChanges || closing) return false;
      for (const file of changes) if (inputs.affects(file)) return false;
      return workspace.textDocuments.every(document => !inputs.affects(document.uri.fsPath) ||
        (!document.isDirty && (!versions.has(document.uri.toString()) ||
          versions.get(document.uri.toString()) === document.version)));
    }
    const editor = window.activeTextEditor;
    const document = resource ? await workspace.openTextDocument(vscode.Uri.parse(resource)) : editor?.document;
    if (!document || document.languageId !== "tangi" || document.uri.scheme !== "file")
      throw new Error("Open a saved Tangi file first.");
    const root = await projectRoot(document.uri.fsPath);
    const inputs = await collectInputs(root);
    if (workspace.textDocuments.some(document => document.isDirty &&
      (document.isUntitled || inputs.affects(document.uri.fsPath))))
      throw new Error(`Save modified project buffers before running ${kind}.`);
    const selected = await projectCompiler(document.uri, root);
    const args: string[] = [kind];
    const [major, minor] = selected.version.split(".").map(Number);
    if (major > 0 || minor >= 31) args.push("--diagnostics-json");
    if (nearest) {
      if (!editor || editor.document !== document) throw new Error("Open the test file first.");
      const name = nearestTest(editor.document.getText(), editor.document.offsetAt(editor.selection.active));
      if (name === undefined) throw new Error("Cursor is not inside a test block.");
      args.push(document.uri.fsPath, `--filter=${name}`, "--exact");
    }
    if (!current()) return;
    taskDiagnostics.clear();
    taskOutput.clear();
    taskOutput.appendLine(`${selected.path} ${args.join(" ")}\nProject: ${root}`);
    const result = await run(selected.path, args, {
      cwd: root, encoding: "utf8", maxBuffer: 16 * 1024 * 1024,
    }).then(output => ({ ...output, failed: false }), (error: unknown) => {
      if (!(error instanceof Error) || !("code" in error) || typeof error.code !== "number" ||
        !("stdout" in error) || typeof error.stdout !== "string" ||
        !("stderr" in error) || typeof error.stderr !== "string") throw error;
      return { stdout: error.stdout, stderr: error.stderr, failed: true };
    });
    if (!current()) return;
    const grouped = new Map<string, vscode.Diagnostic[]>();
    for (const entry of diagnostics(result.stderr)) {
      const file = resolve(root, entry.file);
      const document = await workspace.openTextDocument(vscode.Uri.file(file));
      const line = Math.min(entry.line - 1, document.lineCount - 1);
      const text = document.lineAt(line).text;
      const character = Buffer.from(text).subarray(0, entry.column - 1).toString("utf8").length;
      const point = new vscode.Position(line, character);
      const diagnostic = new vscode.Diagnostic(new vscode.Range(point, point), entry.message,
        entry.severity === "Error" ? vscode.DiagnosticSeverity.Error : vscode.DiagnosticSeverity.Warning);
      diagnostic.source = "Tangi tasks";
      const entries = grouped.get(file) ?? [];
      entries.push(diagnostic);
      grouped.set(file, entries);
    }
    if (!current() || !await inputs.current() || !current()) return;
    taskOutput.append(result.stdout + result.stderr);
    for (const [file, entries] of grouped) taskDiagnostics.set(vscode.Uri.file(file), entries);
    if (grouped.size) void commands.executeCommand("workbench.actions.view.problems");
    if (!current()) return;
    if (!grouped.size && result.failed) taskOutput.show(true);
    if (result.failed) void window.showErrorMessage(`Tangi ${kind} failed. See Problems or Tangi tasks output.`);
    else if (!automatic) void window.showInformationMessage(`Tangi ${kind} passed.`);
  }
  command("check", () => task("check"));
  command("build", resource => task("build", false, resource));
  command("watch", async resource => {
    const document = resource ? await workspace.openTextDocument(vscode.Uri.parse(resource)) : window.activeTextEditor?.document;
    if (!document || document.languageId !== "tangi" || document.uri.scheme !== "file")
      throw new Error("Open a saved Tangi file first.");
    const root = await projectRoot(document.uri.fsPath);
    if (vscode.tasks.taskExecutions.some(execution => execution.task.definition.type === "tangi" && execution.task.definition.root === root))
      return;
    const inputs = await collectInputs(root);
    if (workspace.textDocuments.some(buffer => buffer.isDirty && inputs.affects(buffer.uri.fsPath)))
      throw new Error("Save modified project buffers before starting watch.");
    const selected = await projectCompiler(document.uri, root);
    const watch = new vscode.Task(
      { type: "tangi", root }, workspace.getWorkspaceFolder(document.uri) ?? vscode.TaskScope.Workspace,
      "Watch package and dependencies", "Tangi",
      new vscode.ProcessExecution(selected.path, ["watch", "--explain"], { cwd: root }),
    );
    watch.isBackground = true;
    watch.group = vscode.TaskGroup.Build;
    await vscode.tasks.executeTask(watch);
  });
  command("test", () => task("test"));
  command("testNearest", () => task("test", true));
  command("openDocs", () => vscode.env.openExternal(vscode.Uri.parse(`${docs}/`)), false);
  command(
    "openPlayground",
    () => vscode.env.openExternal(vscode.Uri.parse(`${docs}/playground/`)),
    false,
  );
  command("installCompiler", () => restart("install"));
  command("checkUpdates", () => checkUpdates(true, project()));
  command("updateCompiler", () => checkUpdates(true, project()));
  command("compilerMenu", async () => {
    const selected = project();
    await selected.busy;
    const active = selected.compiler;
    const latest = updates.latest()?.version ?? "not checked";
    const items = ["Compiler information", "Check for updates", "Select executable", "Pin version", "Restart server", "Release notes", "Show logs"];
    const choice = await window.showQuickPick(items, { title: `Tangi ${active?.version ?? ""} · ${active?.source ?? "no compiler"} · ${selected.state} · Latest: ${latest}` });
    if (!choice) return;
    switch (choice) {
      case "Compiler information": return commands.executeCommand("tangi.compilerInfo");
      case "Check for updates": return checkUpdates(true, selected);
      case "Select executable": return commands.executeCommand("tangi.selectCompiler");
      case "Restart server": return selected.restart();
      case "Show logs": return taskOutput.show();
      case "Release notes": return showRelease(active?.version ?? bundledVersion);
      case "Pin version": {
        const version = await window.showInputBox({ prompt: "Exact compiler version or bundled", value: active?.version ?? bundledVersion });
        if (version && version !== "bundled") compare(version, version);
        if (version) await pinVersion(version);
      }
    }
  });
  command("restartServer", () => restart());
  command("compilerInfo", async () => {
    const selected = project();
    await selected.busy;
    const { compiler, state } = selected;
    const details = compiler
      ? `${compiler.source}: ${compiler.path}\nLanguage server: ${state}`
      : `Language server: ${state}`;
    const action = await window.showInformationMessage(
      `Tangi ${compiler?.version ?? "compiler"}`,
      { modal: true, detail: details },
      ...(compiler ? [] : ["Install compiler"]),
      "Select compiler",
      "Installation guide",
    );
    await handleAction(action);
  });
  command("selectCompiler", async () => {
    const config = workspace.getConfiguration("tangi", activeFolder()?.uri);
    const choice = await window.showQuickPick(["Browse for executable…", "Automatic discovery"], {
      title: "Tangi: Select Compiler",
    });
    if (!choice) return;
    let path: string | undefined;
    if (choice.startsWith("Browse")) {
      const files = await window.showOpenDialog({
        canSelectMany: false,
        canSelectFolders: false,
        openLabel: "Use Tangi executable",
      });
      if (!files?.length) return;
      path = files[0].fsPath;
    }
    const settings = config.inspect("serverPath");
    const target =
      settings?.workspaceFolderValue !== undefined
        ? vscode.ConfigurationTarget.WorkspaceFolder
        : settings?.workspaceValue !== undefined
          ? vscode.ConfigurationTarget.Workspace
          : vscode.ConfigurationTarget.Global;
    await config.update("serverPath", path, target);
  });
  command("createProject", async () => {
    const selected = project();
    await selected.busy;
    if (!selected.compiler) await selected.restart("project");
    if (selected.compiler) await createProject(selected.compiler);
  });
  function showEditor(editor: vscode.TextEditor | undefined) {
    if (editor?.document.languageId !== "tangi") return status.hide();
    if (!workspace.isTrusted) { status.text = "Tangi: Single file"; status.show(); return; }
    status.show();
    const selected = project();
    selected.refresh();
    if (selected.state === "Not started") void selected.restart();
  }
  context.subscriptions.push(
    window.onDidChangeActiveTextEditor(showEditor),
    workspace.onDidGrantWorkspaceTrust(async () => {
      restricted?.dispose();
      trustedFeatures();
      showEditor(window.activeTextEditor);
      await Promise.all([...projects.values()].map(value => value.busy));
    }),
    workspace.onDidChangeWorkspaceFolders(event => {
      if (!workspace.isTrusted) return;
      for (const folder of event.removed) {
        const key = folder.uri.toString();
        const removed = projects.get(key);
        projects.delete(key);
        if (removed) disposeProject(removed);
      }
      // Re-register selectors and synchronization against the new ownership map.
      for (const value of projects.values()) void value.restart();
      for (const document of workspace.textDocuments) {
        if (document.languageId !== "tangi") continue;
        const selected = owner(document.uri);
        if (!projects.has(selected.uri.toString())) void project(selected).restart();
      }
      showEditor(window.activeTextEditor);
    }),
    workspace.onDidChangeConfiguration((event) => {
      if (
        event.affectsConfiguration("tangi.serverPath") ||
        event.affectsConfiguration("tangi.compiler")
      )
        for (const [key, value] of projects) {
          const scope = key ? vscode.Uri.parse(key) : undefined;
          if (event.affectsConfiguration("tangi.serverPath", scope) ||
            event.affectsConfiguration("tangi.compiler", scope)) void value.restart();
        }
    }),
  );
  showEditor(window.activeTextEditor);
  await Promise.all([...projects.values()].map(value => value.busy));
}

export async function deactivate() {
  await shutdown?.();
}
