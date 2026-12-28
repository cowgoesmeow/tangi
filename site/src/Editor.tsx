import { useEffect, useRef, useState } from "react";
import { EditorView } from "@codemirror/view";
import { sourceExtensions, outputExtensions } from "./editors";

export default function Editor({
  code,
  label,
  onChange,
}: {
  code: string;
  label: string;
  onChange?: (value: string) => void;
}) {
  const mount = useRef<HTMLDivElement>(null);
  const view = useRef<EditorView | null>(null);
  const [ready, setReady] = useState(false);
  const readOnly = !onChange;
  useEffect(() => {
    const editor = new EditorView({
      parent: mount.current!,
      doc: code,
      extensions: [
        readOnly ? outputExtensions : sourceExtensions,
        EditorView.contentAttributes.of({
          "aria-label": label,
          tabindex: "0",
          spellcheck: "false",
        }),
        EditorView.updateListener.of((update) => {
          if (update.docChanged) onChange?.(update.state.doc.toString());
        }),
      ],
    });
    view.current = editor;
    setReady(true);
    return () => editor.destroy();
  }, [label, readOnly]);
  useEffect(() => {
    const editor = view.current!;
    if (editor.state.doc.toString() !== code)
      editor.dispatch({ changes: { from: 0, to: editor.state.doc.length, insert: code } });
  }, [code]);
  return (
    <div className="snippet">
      {!ready && (
        <pre>
          <code>{code}</code>
        </pre>
      )}
      <div ref={mount} />
    </div>
  );
}
