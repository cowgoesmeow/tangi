"""Workspace refactors preserve unopened files and import semantics."""
import pytest
from .conftest import LspClient, at, open_and_diagnose
from .test_rename import apply_edits, edits_for


@pytest.fixture
def lsp(request):
    client = LspClient(request.config.getoption("--floe-bin"))
    client.initialize()
    yield client
    client.shutdown()


def test_rename_updates_closed_importer_and_rejects_capture(lsp, tmp_path):
    dep = tmp_path / "dep.fl"
    source = "export let value = 1\n"
    dep.write_text(source)
    importer = tmp_path / "main.fl"
    consumer = 'import { value as alias } from "./dep"\nlet result = alias\n'
    importer.write_text(consumer)
    open_and_diagnose(lsp, dep.as_uri(), source)
    line, column = at(source, "value")
    response = lsp.rename(dep.as_uri(), line, column, "fresh")
    assert apply_edits(consumer, edits_for(response, importer.as_uri())) == consumer.replace("value as", "fresh as")
    assert importer.read_text() == consumer
    importer.write_text(consumer + "let fresh = 2\n")
    response = lsp.rename(dep.as_uri(), line, column, "fresh")
    assert "error" in response


def test_organize_imports_preserves_comments_and_is_idempotent(lsp, tmp_path):
    for name in ("a", "z"):
        (tmp_path / f"{name}.fl").write_text(f"export let {name} = 1\n")
    uri = (tmp_path / "main.fl").as_uri()
    source = 'import { z } from "./z"\nimport { a } from "./a"\n// keep this comment\nlet result = z + a\n'
    open_and_diagnose(lsp, uri, source)
    params = {"textDocument": {"uri": uri}, "range": {"start": {"line": 0, "character": 0}, "end": {"line": 0, "character": 0}}, "context": {"diagnostics": [], "only": ["source.organizeImports"]}}
    response = lsp.wait_response(lsp.send("textDocument/codeAction", params))
    action = response["result"][0]
    result = apply_edits(source, action["edit"]["changes"][uri])
    assert result == 'import { a } from "./a"\nimport { z } from "./z"\n// keep this comment\nlet result = z + a\n'
    lsp.send("textDocument/didChange", {"textDocument": {"uri": uri, "version": 2}, "contentChanges": [{"text": result}]}, notification=True)
    assert not lsp.wait_response(lsp.send("textDocument/codeAction", params))["result"]


def test_move_updates_closed_inbound_and_moved_outbound_imports(lsp, tmp_path):
    (tmp_path / "sub").mkdir()
    dep = tmp_path / "dep.fl"
    dep.write_text("export let value = 1\n")
    moved = tmp_path / "moved.fl"
    source = 'import { value } from "./dep"\nexport let result = value\n'
    moved.write_text(source)
    main = tmp_path / "main.fl"
    consumer = 'import { result } from "./moved"\nlet output = result\n'
    main.write_text(consumer)
    open_and_diagnose(lsp, moved.as_uri(), source)
    response = lsp.wait_response(lsp.send("workspace/willRenameFiles", {"files": [{"oldUri": moved.as_uri(), "newUri": (tmp_path / "sub" / "renamed.fl").as_uri()}]}))
    assert apply_edits(source, edits_for(response, moved.as_uri())) == source.replace('"./dep"', '"../dep"')
    assert apply_edits(consumer, edits_for(response, main.as_uri())) == consumer.replace('"./moved"', '"./sub/renamed"')
    assert moved.read_text() == source
    assert not (tmp_path / "sub" / "renamed.fl").exists()

def test_versioned_rename_guards_open_buffer_and_leaves_closed_file_unversioned(request, tmp_path):
    client = LspClient(request.config.getoption("--floe-bin"))
    client.initialize({"workspace": {"workspaceEdit": {"documentChanges": True}}})
    try:
        dep = tmp_path / "dep.fl"
        source = "export let value = 1\n"
        dep.write_text(source)
        main = tmp_path / "main.fl"
        main.write_text('import { value } from "./dep"\nlet result = value\n')
        open_and_diagnose(client, dep.as_uri(), source)
        line, column = at(source, "value")
        response = client.rename(dep.as_uri(), line, column, "fresh")
        edits = {change["textDocument"]["uri"]: change for change in response["result"]["documentChanges"]}
        assert edits[dep.as_uri()]["textDocument"]["version"] == 1
        assert edits[main.as_uri()]["textDocument"].get("version") is None
        assert apply_edits(source, edits[dep.as_uri()]["edits"]) == "export let fresh = 1\n"
    finally:
        client.shutdown()


def test_directory_move_preserves_internal_relative_import(lsp, tmp_path):
    folder = tmp_path / "old"
    folder.mkdir()
    dep = folder / "dep.fl"
    dep.write_text("export let value = 1\n")
    main = folder / "main.fl"
    source = 'import { value } from "./dep"\nlet result = value\n'
    main.write_text(source)
    open_and_diagnose(lsp, main.as_uri(), source)
    response = lsp.wait_response(lsp.send("workspace/willRenameFiles", {"files": [{"oldUri": folder.as_uri(), "newUri": (tmp_path / "new").as_uri()}]}))
    assert response["result"] is None


def test_move_preserves_dotted_stem_and_declaration_import(lsp, tmp_path):
    (tmp_path / "sub").mkdir()
    (tmp_path / "math.shared.fl").write_text("export let value = 2\n")
    (tmp_path / "foreign.d.ts").write_text("export declare const amount: number;\n")
    main = tmp_path / "main.fl"
    source = 'import { value } from "./math.shared"\nimport { amount } from "./foreign"\nlet total = value + amount\n'
    main.write_text(source)
    open_and_diagnose(lsp, main.as_uri(), source)
    response = lsp.wait_response(lsp.send("workspace/willRenameFiles", {"files": [
        {"oldUri": main.as_uri(), "newUri": (tmp_path / "sub" / "main.fl").as_uri()}
    ]}))
    assert apply_edits(source, edits_for(response, main.as_uri())) == source.replace('"./', '"../')
