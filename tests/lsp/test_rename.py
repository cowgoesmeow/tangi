"""Tests for textDocument/rename and textDocument/prepareRename."""

from __future__ import annotations

import pytest

from .conftest import LspClient, URI, at, open_doc
from . import fixtures as F


@pytest.fixture
def lsp(request):
    client = LspClient(request.config.getoption("--tangi-bin"))
    client.initialize()
    yield client
    client.shutdown()


@pytest.fixture(autouse=True)
def isolated_rename_uri(tmp_path, monkeypatch):
    project = tmp_path / "rename-project"
    project.mkdir()
    (project / "package.json").write_text("{}")
    (project / "tsconfig.json").write_text("{}")
    (project / "test.tg").write_text("")
    # Neither a real loose sibling nor an ancestor config enrolls unrelated
    # sources in this buffer's refactor workspace.
    (tmp_path / "unrelated.tg").write_text("let = invalid syntax\n")
    (tmp_path / "tsconfig.json").write_text("{}")
    monkeypatch.setitem(globals(), "URI", (project / "test.tg").as_uri())


def edits_for(workspace_edit: dict | None, uri: str) -> list[dict]:
    if workspace_edit is None:
        return []
    result = workspace_edit.get("result")
    if not result:
        return []
    return result.get("changes", {}).get(uri, [])


def apply_edits(source: str, edits: list[dict]) -> str:
    """Apply LSP TextEdits to a source string. Edits are applied right-to-left
    so earlier offsets stay valid."""
    lines = source.split("\n")

    def offset(pos: dict) -> int:
        return sum(len(l) + 1 for l in lines[: pos["line"]]) + pos["character"]

    spans = sorted(
        ((offset(e["range"]["start"]), offset(e["range"]["end"]), e["newText"]) for e in edits),
        reverse=True,
    )
    result = source
    for start, end, new_text in spans:
        result = result[:start] + new_text + result[end:]
    return result


class TestPrepareRename:
    def test_only_the_implicit_contract_result_is_read_only(self, lsp):
        source = (
            "fn id(x: number): number ensures result == x { x }\n"
            "fn ordinary(result: number): number { result }\n"
        )
        open_doc(lsp, URI, source)
        line, col = at(source, "result")
        assert lsp.prepare_rename(URI, line, col)["result"] is None
        assert lsp.rename(URI, line, col, "answer")["result"] is None
        line, col = at(source, "result", nth=2)
        edits = edits_for(lsp.rename(URI, line, col, "answer"), URI)
        assert apply_edits(source, edits) == (
            "fn id(x: number): number ensures result == x { x }\n"
            "fn ordinary(answer: number): number { answer }\n"
        )

    def test_returns_range_on_fn_definition(self, lsp):
        open_doc(lsp, URI, F.GOTO_DEF)
        line, col = at(F.GOTO_DEF, "add")
        resp = lsp.prepare_rename(URI, line, col)
        assert resp is not None and resp.get("result") is not None
        rng = resp["result"]
        assert rng["start"] == {"line": line, "character": col}
        assert rng["end"] == {"line": line, "character": col + len("add")}

    def test_returns_range_on_fn_usage(self, lsp):
        open_doc(lsp, URI, F.GOTO_DEF)
        # Second occurrence of "add" — the call site.
        line, col = at(F.GOTO_DEF, "add", nth=1)
        resp = lsp.prepare_rename(URI, line, col)
        assert resp is not None and resp.get("result") is not None
        rng = resp["result"]
        assert rng["start"] == {"line": line, "character": col}

    def test_returns_null_off_identifier(self, lsp):
        open_doc(lsp, URI, F.GOTO_DEF)
        # Position 0,0 lands on `let`, not on a tracked symbol.
        resp = lsp.prepare_rename(URI, 0, 0)
        assert resp is not None and resp.get("result") is None


class TestRename:
    def test_renames_fn_def_and_usage(self, lsp):
        open_doc(lsp, URI, F.GOTO_DEF)
        line, col = at(F.GOTO_DEF, "add")
        resp = lsp.rename(URI, line, col, "sum")
        edits = edits_for(resp, URI)
        assert len(edits) == 2, f"Expected def + 1 usage, got {len(edits)} edits"
        new_source = apply_edits(F.GOTO_DEF, edits)
        assert "fn sum(a: number, b: number)" in new_source
        assert "sum(1, 2)" in new_source
        assert "add" not in new_source

    def test_rename_from_usage_site(self, lsp):
        open_doc(lsp, URI, F.GOTO_DEF)
        line, col = at(F.GOTO_DEF, "add", nth=1)
        resp = lsp.rename(URI, line, col, "sum")
        new_source = apply_edits(F.GOTO_DEF, edits_for(resp, URI))
        assert "add" not in new_source
        assert "fn sum(" in new_source and "sum(1, 2)" in new_source

    def test_renames_const(self, lsp):
        open_doc(lsp, URI, F.MULTIPLE_FNS)
        line, col = at(F.MULTIPLE_FNS, "a = first")
        # Cursor on the `a` of `const a = first(1)`.
        resp = lsp.rename(URI, line, col, "alpha")
        new_source = apply_edits(F.MULTIPLE_FNS, edits_for(resp, URI))
        assert "const alpha = first(1)" in new_source
        assert "const b = second(alpha)" in new_source

    def test_renames_all_three_call_sites(self, lsp):
        open_doc(lsp, URI, F.MULTIPLE_FNS)
        line, col = at(F.MULTIPLE_FNS, "first")
        resp = lsp.rename(URI, line, col, "primero")
        edits = edits_for(resp, URI)
        # Definition + two call sites (const a = first(1), const d = first(...)).
        assert len(edits) == 3
        new_source = apply_edits(F.MULTIPLE_FNS, edits)
        assert "first" not in new_source
        assert new_source.count("primero") == 3

    def test_returns_null_off_identifier(self, lsp):
        open_doc(lsp, URI, F.GOTO_DEF)
        resp = lsp.rename(URI, 0, 0, "foo")
        assert resp is not None and resp.get("result") is None

    def test_invalid_new_name_returns_error(self, lsp):
        open_doc(lsp, URI, F.GOTO_DEF)
        line, col = at(F.GOTO_DEF, "add")
        resp = lsp.rename(URI, line, col, "2bad")
        assert resp is not None
        assert resp.get("error") is not None


class TestRenameBindingIdentity:
    def test_shadowed_local_does_not_rename_outer_binding(self, lsp):
        source = (
            "const value = 1\n"
            "fn inner(): number {\nconst value = 2\nvalue\n}\n"
            "const outer = value\n"
        )
        open_doc(lsp, URI, source)
        line, col = at(source, "value", nth=2)
        renamed = apply_edits(source, edits_for(lsp.rename(URI, line, col, "local"), URI))
        assert renamed == (
            "const value = 1\n"
            "fn inner(): number {\nconst local = 2\nlocal\n}\n"
            "const outer = value\n"
        )

    def test_parameter_identity_is_not_the_last_same_named_parameter(self, lsp):
        source = (
            "fn first(value: number): number { value }\n"
            "fn second(value: number): number { value }\n"
        )
        open_doc(lsp, URI, source)
        line, col = at(source, "value")
        renamed = apply_edits(source, edits_for(lsp.rename(URI, line, col, "arg"), URI))
        assert renamed == (
            "fn first(arg: number): number { arg }\n"
            "fn second(value: number): number { value }\n"
        )

    def test_same_word_in_string_is_not_a_definition_site(self, lsp):
        source = 'fn value(): string { "value" }\n'
        open_doc(lsp, URI, source)
        line, col = at(source, "value", nth=1)
        assert lsp.prepare_rename(URI, line, col)["result"] is None
        assert lsp.rename(URI, line, col, "other")["result"] is None

    def test_definition_name_is_a_whole_token(self, lsp):
        source = "export const port = 1\nconst result = port\n"
        open_doc(lsp, URI, source)
        line, col = at(source, "port", nth=1)
        renamed = apply_edits(source, edits_for(lsp.rename(URI, line, col, "socket"), URI))
        assert renamed == "export const socket = 1\nconst result = socket\n"

    def test_references_of_parameter_exclude_same_named_parameter(self, lsp):
        source = (
            "fn first(value: number): number { value }\n"
            "fn second(value: number): number { value }\n"
        )
        open_doc(lsp, URI, source)
        line, col = at(source, "value", nth=1)
        refs = lsp.references(URI, line, col)["result"]
        assert len(refs) == 2
        assert all(ref["range"]["start"]["line"] == 0 for ref in refs)
