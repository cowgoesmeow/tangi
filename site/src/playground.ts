import { minimalSetup } from "codemirror";
import { EditorState } from "@codemirror/state";
import { EditorView, lineNumbers, highlightActiveLine } from "@codemirror/view";
import {
  StreamLanguage,
  HighlightStyle,
  syntaxHighlighting,
  bracketMatching,
} from "@codemirror/language";
import { javascript } from "@codemirror/lang-javascript";
import { tags } from "@lezer/highlight";
import { demos } from "./demos";
import type { Preview } from "./compiler.worker";

const floe = StreamLanguage.define({
  token(stream) {
    if (stream.eatSpace()) return null;
    if (stream.match(/^\/\/.*/)) return "comment";
    if (stream.match(/^(?:"(?:\\.|[^"\\])*"?|`(?:\\.|[^`\\])*`?)/)) return "string";
    if (
      stream.match(
        /^(?:export|import|from|trusted|type|fn|const|let|match|when|if|else|for|async|await|test|assert|true|false)\b/,
      )
    )
      return "keyword";
    if (stream.match(/^[A-Z]\w*/)) return "typeName";
    if (stream.match(/^\d+(?:\.\d+)?/)) return "number";
    if (stream.match(/^(?:\|>|->|=>|\?)/)) return "operator";
    if (!stream.match(/^\w+/)) stream.next();
    return null;
  },
});
const colors = HighlightStyle.define([
  { tag: tags.keyword, color: "light-dark(#6935aa,#cfadff)" },
  { tag: tags.typeName, color: "light-dark(#00675e,#59e2ce)" },
  { tag: tags.string, color: "light-dark(#276629,#a7df91)" },
  { tag: tags.number, color: "light-dark(#9b2652,#ffa7d4)" },
  { tag: tags.operator, color: "var(--ice)" },
  { tag: tags.comment, color: "light-dark(#516479,#a2b3c9)" },
]);
const sample = document.querySelector<HTMLSelectElement>("#sample")!;
const status = document.querySelector<HTMLElement>("#status")!;
const messages = document.querySelector<HTMLElement>("#messages")!;
const notice = document.querySelector<HTMLElement>("#notice")!;
const copy = document.querySelector<HTMLButtonElement>("#copy")!;
const example = new URLSearchParams(location.search).get("example");
sample.value = (demos.find((d) => d.file === example) ?? demos[0]).file;
const selected = () => demos[sample.selectedIndex].source;
function initialSource() {
  if (!location.hash) return selected();
  try {
    return decodeURIComponent(atob(location.hash.slice(1)));
  } catch {
    notice.textContent = "Invalid share link. Showing the example instead.";
    return selected();
  }
}
const common = [minimalSetup, lineNumbers(), syntaxHighlighting(colors)];
const output = new EditorView({
  parent: document.querySelector("#output")!,
  extensions: [
    common,
    javascript({ typescript: true, jsx: true }),
    EditorState.readOnly.of(true),
    EditorView.editable.of(false),
    EditorView.contentAttributes.of({ "aria-label": "Generated TypeScript", tabindex: "0" }),
  ],
});
const source = new EditorView({
  parent: document.querySelector("#source")!,
  doc: initialSource(),
  extensions: [
    common,
    floe,
    bracketMatching(),
    highlightActiveLine(),
    EditorState.tabSize.of(4),
    EditorView.contentAttributes.of({ "aria-label": "Floe source", spellcheck: "false" }),
    EditorView.updateListener.of((update) => {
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
function unavailable() {
  worker?.terminate();
  worker = undefined;
  status.textContent = "Compiler unavailable. Edit to retry or reload the page.";
  replace(output, "");
}
function schedule() {
  const revision = ++id;
  copy.disabled = true;
  messages.textContent = "";
  if (worker) status.textContent = "Checking…";
  window.clearTimeout(debounce);
  debounce = window.setTimeout(() => {
    if (!worker) {
      worker = new Worker(new URL("./compiler.worker.ts", import.meta.url), { type: "module" });
      worker.onerror = unavailable;
      worker.onmessage = ({
        data,
      }: MessageEvent<{ id: number; result: Preview; error?: boolean }>) => {
        if (data.error) return unavailable();
        if (data.id !== id) return;
        const { output: code, diagnostics, success } = data.result;
        replace(output, code);
        copy.disabled = !code;
        status.textContent = success
          ? diagnostics.length
            ? "Compiled with diagnostics"
            : "Compiled successfully"
          : "Check your code";
        messages.textContent = diagnostics
          .map((d) => `${d.line}:${d.column} · ${d.code || d.severity} — ${d.message}`)
          .join("\n");
      };
    }
    worker.postMessage({ id: revision, source: source.state.doc.toString() });
  }, 180);
}
schedule();
function reset() {
  history.replaceState(null, "", `?example=${sample.value}`);
  replace(source, selected());
}
sample.onchange = reset;
document.querySelector("#reset")!.addEventListener("click", reset);
async function clipboard(text: string, label: string) {
  try {
    await navigator.clipboard.writeText(text);
    notice.textContent = `${label} copied.`;
  } catch {
    notice.textContent =
      label === "Link"
        ? "Copy the link from the address bar."
        : "Select the output and copy it manually.";
  }
}
copy.onclick = () => clipboard(output.state.doc.toString(), "Output");
document.querySelector("#share")!.addEventListener("click", () => {
  const url = new URL(location.href);
  url.hash = btoa(encodeURIComponent(source.state.doc.toString()));
  history.replaceState(null, "", url);
  void clipboard(url.href, "Link");
});
