"""Match arm snippets belong only to the actual subject union."""

from .conftest import open_doc
from .test_editor_completions import items


def snippets(lsp, uri, source):
    open_doc(lsp, uri, source)
    lines = source.splitlines()
    return {item["label"]: item["insertText"]
            for item in items(lsp.completion(uri, len(lines) - 1, len(lines[-1])))
            if item.get("insertTextFormat") == 2 and item.get("detail") == "match variant"}


def test_option_variable_filters_unrelated_variants(lsp, tmp_path):
    uri = (tmp_path / "option.fl").as_uri()
    source = ("enum Color { Red, Blue, }\n"
              "const value: Option<number> = Some(2)\n"
              "const result = match value {\n    ")
    assert snippets(lsp, uri, source) == {
        "Some": "Some($1) -> $0,", "None": "None -> $0,",
    }


def test_imported_union_keeps_named_shape_and_filters_local_union(lsp, tmp_path):
    (tmp_path / "quote.fl").write_text(
        "export enum Quote { Empty, Packed { bags: number }, }\n"
    )
    uri = (tmp_path / "imported.fl").as_uri()
    source = ('import { Quote, Empty, Packed } from "./quote"\n'
              'enum Color { Red, Blue, }\n'
              'const value: Quote = Empty\n'
              'const result = match value {\n    ')
    assert snippets(lsp, uri, source) == {
        "Empty": "Empty -> $0,", "Packed": "Packed { bags: $1 } -> $0,",
    }


def test_unresolved_subject_has_no_variant_snippets(lsp, tmp_path):
    uri = (tmp_path / "unknown.fl").as_uri()
    source = "enum Color { Red, Blue, }\nconst result = match missing {\n    "
    assert snippets(lsp, uri, source) == {}
