import { useEffect, useRef, useState } from "react";
import type { Preview } from "./compiler.worker";
import Editor from "./Editor";

interface Props {
  initial: string;
  title: string;
  alternative?: string;
  file?: string;
  drafts?: Map<string, string>;
  showOutput?: boolean;
}
export default function LiveLesson({
  initial,
  title,
  alternative,
  file,
  drafts,
  showOutput = false,
}: Props) {
  const [source, setSource] = useState(drafts?.get(title) ?? initial);
  const [output, setOutput] = useState<Preview>();
  const [failed, setFailed] = useState(false);
  const [panel, setPanel] = useState(showOutput ? "generated" : "diagnostics");
  const revision = useRef(0);
  const worker = useRef<Worker | null>(null);
  useEffect(() => {
    const compiler = new Worker(new URL("./compiler.worker.ts", import.meta.url), {
      type: "module",
    });
    worker.current = compiler;
    compiler.onmessage = ({ data }) => {
      if (data.id !== undefined && data.id !== revision.current) return;
      setFailed(!!data.error);
      setOutput(data.result);
    };
    compiler.onerror = () => setFailed(true);
    return () => compiler.terminate();
  }, []);
  useEffect(() => {
    const id = ++revision.current;
    setOutput(undefined);
    const timer = setTimeout(() => worker.current?.postMessage({ id, source }), 180);
    return () => clearTimeout(timer);
  }, [source]);
  function edit(value: string) {
    drafts?.set(title, value);
    setSource(value);
  }
  const status = failed
    ? "Compiler unavailable. Reload to retry."
    : !output
      ? "Checking…"
      : output.success
        ? "Compiled successfully"
        : "Check your code";
  const messages = output?.diagnostics
    .map((d) => `${d.line}:${d.column} · ${d.code || d.severity} — ${d.message}`)
    .join("\n");
  const link = `/playground/${file ? "?example=" + file : ""}#${btoa(encodeURIComponent(source))}`;
  return (
    <div className="live" data-pagefind-ignore>
      <div className="live-bar">
        <strong>{title}</strong>
        <button onClick={() => edit(initial)}>Reset</button>
        <a href={link}>Open in editor ↗</a>
      </div>
      <Editor code={source} label={`Edit ${title}`} onChange={edit} />
      <div className="live-bar" role="group" aria-label="Compiler view">
        <button aria-pressed={panel === "diagnostics"} onClick={() => setPanel("diagnostics")}>
          Diagnostics
        </button>
        <button aria-pressed={panel === "generated"} onClick={() => setPanel("generated")}>
          Generated TS
        </button>
        {alternative && (
          <button aria-pressed={panel === "original"} onClick={() => setPanel("original")}>
            Original TS
          </button>
        )}
      </div>
      <div role="status" className="verdict" data-error={!!output && !output.success}>
        {status}
        {messages && <div>{messages}</div>}
      </div>
      {panel === "generated" && output?.output && (
        <Editor code={output.output} label="Generated TypeScript" />
      )}
      {panel === "original" && alternative && (
        <Editor code={alternative} label="Original TypeScript" />
      )}
    </div>
  );
}
