import { EditorView, lineNumbers, highlightActiveLine } from "@codemirror/view";
import { sourceExtensions, outputExtensions } from "./editors";
import { demos } from "./demos";
import type { Preview } from "./compiler.worker";

const element = <T extends HTMLElement>(id: string) => document.getElementById(id) as T;
const root = element("workbench");
const sample = element<HTMLSelectElement>("sample");
const status = element("status");
const messages = element("messages");
const notice = element("notice");
const copy = element<HTMLButtonElement>("copy");
const downloadOutput = element<HTMLButtonElement>("download-output");
const recover = element<HTMLButtonElement>("recover");
const diagnosticsPanel = element<HTMLDetailsElement>("diagnostics");
const storageKey = "tangi-workbench-draft-v1";
const example = new URLSearchParams(location.search).get("example");
sample.value = (demos.find((d) => d.file === example) ?? demos[0]!).file;
let draft: string | null = null;
try {
  draft = localStorage.getItem(storageKey);
} catch {
  /* Storage is optional. */
}
function initialSource() {
  if (location.hash) {
    try {
      return decodeURIComponent(atob(location.hash.slice(1)));
    } catch {
      notice.textContent = "Invalid share link. Showing the example instead.";
      return demos.find((d) => d.file === sample.value)!.source;
    }
  }
  if (!example && draft !== null) {
    notice.textContent = "Recovered your last local draft.";
    return draft;
  }
  return demos.find((d) => d.file === sample.value)!.source;
}
const initial = initialSource();
recover.hidden = draft === null || draft === initial;
const output = new EditorView({
  parent: element("output"),
  extensions: [
    lineNumbers(),
    outputExtensions,
    EditorView.contentAttributes.of({ "aria-label": "Generated TypeScript", tabindex: "0" }),
  ],
});
const source = new EditorView({
  parent: element("source"),
  doc: initial,
  extensions: [
    lineNumbers(),
    sourceExtensions,
    highlightActiveLine(),
    EditorView.contentAttributes.of({ "aria-label": "Tangi source", spellcheck: "false" }),
    EditorView.updateListener.of((update) => {
      if (update.selectionSet || update.docChanged) {
        const head = update.state.selection.main.head;
        const line = update.state.doc.lineAt(head);
        element("cursor").textContent = `Ln ${line.number}, Col ${head - line.from + 1}`;
      }
      if (update.docChanged) {
        notice.textContent = "";
        schedule();
      }
    }),
  ],
});
function replace(view: EditorView, insert: string) {
  view.dispatch({
    changes: { from: 0, to: view.state.doc.length, insert },
    selection: { anchor: 0 },
    scrollIntoView: true,
  });
}
let id = 0;
let debounce: number;
let worker: Worker | undefined;
let compiledSource = "";
function unavailable() {
  worker?.terminate();
  worker = undefined;
  status.textContent = "Compiler unavailable. Edit to retry or reload.";
  status.dataset.state = "error";
  copy.disabled = downloadOutput.disabled = true;
  replace(output, "");
}
function setPanel(panel: "source" | "output") {
  root.dataset.panel = panel;
  element("tab-source").setAttribute("aria-pressed", String(panel === "source"));
  element("tab-output").setAttribute("aria-pressed", String(panel === "output"));
  requestAnimationFrame(() => {
    source.requestMeasure();
    output.requestMeasure();
  });
}
function renderDiagnostics(diagnostics: Preview["diagnostics"]) {
  messages.replaceChildren();
  element("diagnostic-count").textContent = String(diagnostics.length);
  diagnosticsPanel.open = diagnostics.length > 0;
  if (!diagnostics.length) {
    const empty = document.createElement("p");
    empty.textContent = "No diagnostics. Looking good.";
    messages.append(empty);
  }
  for (const diagnostic of diagnostics) {
    const button = document.createElement("button");
    button.type = "button";
    button.textContent = `${diagnostic.line}:${diagnostic.column} · ${diagnostic.code || diagnostic.severity} — ${diagnostic.message}`;
    button.title = "Jump to this diagnostic";
    button.onclick = () => {
      if (source.state.doc.toString() !== compiledSource) return;
      const line = source.state.doc.line(
        Math.min(source.state.doc.lines, Math.max(1, diagnostic.line)),
      );
      const anchor = Math.min(line.to, line.from + Math.max(0, diagnostic.column - 1));
      setPanel("source");
      source.dispatch({
        selection: { anchor },
        effects: EditorView.scrollIntoView(anchor, { y: "center" }),
      });
      source.focus();
    };
    messages.append(button);
  }
}
function schedule() {
  const revision = ++id;
  copy.disabled = downloadOutput.disabled = true;
  messages.replaceChildren();
  element("diagnostic-count").textContent = "…";
  status.textContent = worker ? "Compiling…" : "Loading compiler…";
  status.dataset.state = "pending";
  window.clearTimeout(debounce);
  debounce = window.setTimeout(() => {
    const text = source.state.doc.toString();
    try {
      localStorage.setItem(storageKey, text);
    } catch {
      notice.textContent = "Local saving is unavailable. Share or download to keep your work.";
    }
    try {
      if (!worker) {
        worker = new Worker(new URL("./compiler.worker.ts", import.meta.url), { type: "module" });
        worker.onerror = unavailable;
        worker.onmessage = ({
          data,
        }: MessageEvent<{ id: number; result: Preview; error?: boolean }>) => {
          if (data.id !== undefined && data.id !== id) return;
          if (data.error) return unavailable();
          compiledSource = source.state.doc.toString();
          const { output: code, diagnostics, success } = data.result;
          replace(output, code);
          copy.disabled = downloadOutput.disabled = !code;
          status.dataset.state = success ? "success" : "error";
          status.textContent = success
            ? diagnostics.length
              ? "Compiled with diagnostics"
              : "Compiled successfully"
            : "Check your code";
          renderDiagnostics(diagnostics);
        };
      }
      worker.postMessage({ id: revision, source: text });
    } catch {
      unavailable();
    }
  }, 180);
}
schedule();
function reset() {
  const url = new URL(location.href);
  url.searchParams.set("example", sample.value);
  url.hash = "";
  history.replaceState(null, "", url);
  const text = demos.find((d) => d.file === sample.value)!.source;
  if (source.state.doc.toString() === text) schedule();
  else replace(source, text);
  notice.textContent = "Example restored.";
}
sample.onchange = reset;
element("reset").onclick = reset;
recover.onclick = () => {
  if (draft === null) return;
  replace(source, draft);
  recover.hidden = true;
  notice.textContent = "Previous local draft recovered.";
};
async function clipboard(text: string, label: string) {
  try {
    await navigator.clipboard.writeText(text);
    notice.textContent = `${label} copied.`;
  } catch {
    notice.textContent =
      label === "Link"
        ? "Copy the link from the address bar."
        : "Select the code and copy it manually.";
  }
}
copy.onclick = () => void clipboard(output.state.doc.toString(), "Output");
element("copy-source").onclick = () => void clipboard(source.state.doc.toString(), "Source");
function share() {
  const url = new URL(location.href);
  url.hash = btoa(encodeURIComponent(source.state.doc.toString()));
  history.replaceState(null, "", url);
  void clipboard(url.href, "Link");
}
element("share").onclick = share;
function download(text: string, filename: string) {
  const url = URL.createObjectURL(new Blob([text], { type: "text/plain;charset=utf-8" }));
  const link = document.createElement("a");
  link.href = url;
  link.download = filename;
  link.click();
  window.setTimeout(() => URL.revokeObjectURL(url), 1000);
  notice.textContent = `Downloaded ${filename}.`;
}
element("download-source").onclick = () => download(source.state.doc.toString(), "main.tg");
downloadOutput.onclick = () => download(output.state.doc.toString(), "main.ts");
element("tab-source").onclick = () => setPanel("source");
element("tab-output").onclick = () => setPanel("output");
element("split").oninput = (event) => {
  root.style.setProperty("--split", `${(event.target as HTMLInputElement).value}%`);
  source.requestMeasure();
  output.requestMeasure();
};
element("layout").onclick = () => {
  const stacked = root.dataset.layout !== "stack";
  root.dataset.layout = stacked ? "stack" : "split";
  element("layout").textContent = stacked ? "Split panels" : "Stack panels";
  element("layout").setAttribute("aria-pressed", String(stacked));
  source.requestMeasure();
  output.requestMeasure();
};
function focusMode(enabled: boolean) {
  root.dataset.focus = String(enabled);
  element("focus").textContent = enabled ? "Exit focus" : "Focus mode";
  element("focus").setAttribute("aria-pressed", String(enabled));
  source.requestMeasure();
  output.requestMeasure();
}
element("focus").onclick = () => focusMode(root.dataset.focus !== "true");
document.addEventListener("keydown", (event) => {
  if ((event.ctrlKey || event.metaKey) && event.shiftKey && event.key.toLowerCase() === "s") {
    event.preventDefault();
    share();
  }
  if (event.key === "Escape" && root.dataset.focus === "true") {
    focusMode(false);
    element("focus").focus();
  }
});
window.addEventListener("pagehide", () => {
  try {
    localStorage.setItem(storageKey, source.state.doc.toString());
  } catch {
    /* Storage is optional. */
  }
});
