"""Binding-safe editor operations over the live, linked module graph."""

import pytest

from .conftest import LspClient, at, open_and_diagnose, open_doc
from .test_project_state import workspace_package
from .test_rename import apply_edits, edits_for


@pytest.fixture
def lsp(request):
    client = LspClient(request.config.getoption("--tangi-bin"))
    client.initialize()
    yield client
    client.shutdown()


def test_linked_tangi_rename_uses_unsaved_source_and_preserves_aliases(lsp, tmp_path):
    app, package, _ = workspace_package(tmp_path)
    dep = package / "src" / "index.tg"
    dep.write_text("export fn stale(): number { 0 }\n")
    live = "// value and fresh are not edits\nexport fn value(): number { 1 }\n"
    main = app / "main.tg"
    source = ('import { value } from "@demo/shared"\n'
              'import { value as alias } from "@demo/shared/extra"\n'
              'const result = value() + alias()\n'
              'const text = "value and fresh"\n')
    open_doc(lsp, dep.as_uri(), live)
    assert not open_and_diagnose(lsp, main.as_uri(), source).errors

    line, col = at(source, "value()")
    refs = lsp.references(main.as_uri(), line, col)["result"]
    assert {(ref["uri"], ref["range"]["start"]["line"]) for ref in refs} == {
        (dep.as_uri(), 1), (main.as_uri(), 0), (main.as_uri(), 1), (main.as_uri(), 2),
    }
    assert len(refs) == 5
    response = lsp.rename(main.as_uri(), line, col, "fresh")
    assert response and "error" not in response, response
    assert set(response["result"]["changes"]) == {main.as_uri(), dep.as_uri()}
    assert apply_edits(live, edits_for(response, dep.as_uri())) == live.replace(
        "fn value()", "fn fresh()"
    )
    assert apply_edits(source, edits_for(response, main.as_uri())) == (
        'import { fresh } from "@demo/shared"\n'
        'import { fresh as alias } from "@demo/shared/extra"\n'
        'const result = fresh() + alias()\n'
        'const text = "value and fresh"\n'
    )
    assert dep.read_text() == "export fn stale(): number { 0 }\n"


def test_unsaved_only_relative_module_participates_in_rename(lsp, tmp_path):
    dep = tmp_path / "new.tg"
    main = tmp_path / "main.tg"
    live = "export const value = 1\n"
    source = 'import { value } from "./new"\nconst result = value\n'
    open_doc(lsp, dep.as_uri(), live)
    assert not open_and_diagnose(lsp, main.as_uri(), source).errors
    line, col = at(live, "value")
    response = lsp.rename(dep.as_uri(), line, col, "fresh")
    assert apply_edits(live, edits_for(response, dep.as_uri())) == "export const fresh = 1\n"
    assert apply_edits(source, edits_for(response, main.as_uri())) == source.replace("value", "fresh")
    assert not dep.exists()


@pytest.mark.parametrize("source", [
    "const value = 1\nconst other = 2\nconst result = value + other\n",
    "const value = 1\nfn inner(other: number): number { value + other }\n",
    "const other = 1\nfn inner(value: number): number { value + other }\n",
])
def test_rename_rejects_collisions_and_capture(lsp, tmp_path, source):
    uri = (tmp_path / "capture.tg").as_uri()
    open_doc(lsp, uri, source)
    line, col = at(source, "value")
    response = lsp.rename(uri, line, col, "other")
    assert response and response.get("error"), response
    assert not response.get("result")


def test_export_rename_rejects_capture_in_linked_importer(lsp, tmp_path):
    app, package, _ = workspace_package(tmp_path)
    dep = package / "src" / "index.tg"
    live = "export const value = 1\n"
    dep.write_text(live)
    open_doc(lsp, dep.as_uri(), live)
    main = (app / "main.tg").as_uri()
    source = ('import { value } from "@demo/shared"\n'
              'fn run(other: number): number { value + other }\n')
    open_doc(lsp, main, source)
    line, col = at(live, "value")
    response = lsp.rename(dep.as_uri(), line, col, "other")
    assert response and response.get("error"), response


@pytest.mark.parametrize("extension", ["ts", "d.ts"])
def test_foreign_imported_spelling_cannot_be_renamed(lsp, tmp_path, extension):
    (tmp_path / f"sdk.{extension}").write_text("export declare function value(): number;\n")
    uri = (tmp_path / "main.tg").as_uri()
    source = 'import { value } from "./sdk"\nconst result = value()\n'
    open_doc(lsp, uri, source)
    for nth in (0, 1):
        line, col = at(source, "value", nth=nth)
        assert lsp.prepare_rename(uri, line, col)["result"] is None
        assert lsp.rename(uri, line, col, "fresh")["result"] is None


def test_foreign_explicit_alias_can_be_renamed_locally(lsp, tmp_path):
    (tmp_path / "sdk.ts").write_text("export declare function value(): number;\n")
    uri = (tmp_path / "main.tg").as_uri()
    source = 'import { value as local } from "./sdk"\nconst result = local()\n'
    open_doc(lsp, uri, source)
    line, col = at(source, "value")
    assert lsp.prepare_rename(uri, line, col)["result"] is None
    assert lsp.rename(uri, line, col, "fresh")["result"] is None
    line, col = at(source, "local", nth=1)
    response = lsp.rename(uri, line, col, "fresh")
    assert set(response["result"]["changes"]) == {uri}
    assert apply_edits(source, edits_for(response, uri)) == source.replace("local", "fresh")


@pytest.mark.parametrize("new_name", ["let", "import", "class", "true"])
def test_reserved_binding_names_are_rejected(lsp, tmp_path, new_name):
    uri = (tmp_path / "keywords.tg").as_uri()
    source = "const value = 1\nconst result = value\n"
    open_doc(lsp, uri, source)
    line, col = at(source, "value")
    response = lsp.rename(uri, line, col, new_name)
    assert response and response.get("error"), response


def test_comments_and_strings_are_neither_sites_nor_collisions(lsp, tmp_path):
    uri = (tmp_path / "comments.tg").as_uri()
    source = '// value fresh\nconst value = "value fresh"\nconst result = value\n'
    open_doc(lsp, uri, source)
    line, col = at(source, "value")
    assert lsp.prepare_rename(uri, line, col)["result"] is None
    assert lsp.rename(uri, line, col, "fresh")["result"] is None
    line, col = at(source, "value", nth=2)
    assert lsp.prepare_rename(uri, line, col)["result"] is None
    line, col = at(source, "value", nth=1)
    response = lsp.rename(uri, line, col, "fresh")
    assert apply_edits(source, edits_for(response, uri)) == (
        '// value fresh\nconst fresh = "value fresh"\nconst result = fresh\n'
    )


def test_changed_importer_references_and_edits_use_current_buffer(lsp, tmp_path):
    dep = tmp_path / "dep.tg"
    dep.write_text("export const value = 1\n")
    open_doc(lsp, dep.as_uri(), dep.read_text())
    uri = (tmp_path / "main.tg").as_uri()
    initial = 'import { value } from "./dep"\nconst first = value\n'
    open_doc(lsp, uri, initial)
    current = '// unsaved\n' + initial + 'const second = value\n'
    lsp.send("textDocument/didChange", {
        "textDocument": {"uri": uri, "version": 2},
        "contentChanges": [{"text": current}],
    }, notification=True)
    assert lsp.collect_notifications(
        "textDocument/publishDiagnostics", uri=uri, timeout=10,
    )
    line, col = at(current, "value", nth=2)
    refs = lsp.references(uri, line, col)["result"]
    assert len(refs) == 4
    assert {ref["range"]["start"]["line"] for ref in refs if ref["uri"] == uri} == {1, 2, 3}
    response = lsp.rename(uri, line, col, "fresh")
    assert apply_edits(current, edits_for(response, uri)) == current.replace("value", "fresh")
    assert apply_edits(dep.read_text(), edits_for(response, dep.as_uri())) == "export const fresh = 1\n"


def test_references_of_foreign_alias_stay_in_tangi_buffer(lsp, tmp_path):
    foreign = tmp_path / "sdk.ts"
    foreign.write_text("export declare function value(): number;\n")
    uri = (tmp_path / "main.tg").as_uri()
    source = 'import { value as local } from "./sdk"\nconst result = local()\n'
    open_doc(lsp, uri, source)
    line, col = at(source, "local", nth=1)
    refs = lsp.references(uri, line, col)["result"]
    assert len(refs) == 2
    assert all(ref["uri"] == uri for ref in refs)
    assert {ref["range"]["start"]["line"] for ref in refs} == {0, 1}
