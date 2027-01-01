import { minimalSetup } from "codemirror";
import { EditorState } from "@codemirror/state";
import { EditorView } from "@codemirror/view";
import {
  StreamLanguage,
  HighlightStyle,
  syntaxHighlighting,
  bracketMatching,
} from "@codemirror/language";
import { javascript } from "@codemirror/lang-javascript";
import { tags } from "@lezer/highlight";
const tangi = StreamLanguage.define({
  token(stream) {
    if (stream.eatSpace()) return null;
    if (stream.match(/^\/\/.*/)) return "comment";
    if (stream.match(/^r#[a-zA-Z_$][a-zA-Z0-9_$]*/)) return "variableName";
    if (stream.match(/^(?:"(?:\\.|[^"\\])*"?|`(?:\\.|[^`\\])*`?)/)) return "string";
    if (
      stream.match(
        /^(?:export|internal|import|from|type|brand|struct|enum|impl|trait|self|fn|const|let|match|when|if|else|for|async|await|test|assert|throw|try|catch|finally|never|readonly|typeof|return|true|false)\b/,
      )
    )
      return "keyword";
    if (stream.match(/^[A-Z]\w*/)) return "typeName";
    if (stream.match(/^\d+(?:\.\d+)?/)) return "number";
    if (stream.match(/^(?:\|>\??|->|=>|[?=|&+*/%!-])/)) return "operator";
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
const common = [minimalSetup, syntaxHighlighting(colors)];
export const sourceExtensions = [common, tangi, bracketMatching(), EditorState.tabSize.of(4)];
export const outputExtensions = [
  common,
  javascript({ typescript: true, jsx: true }),
  EditorState.readOnly.of(true),
  EditorView.editable.of(false),
];
