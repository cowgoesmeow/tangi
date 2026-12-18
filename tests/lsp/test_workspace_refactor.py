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


@pytest.mark.parametrize("configured", [False, True])
def test_move_preserves_dotted_stem_and_declaration_import(lsp, tmp_path, configured):
    if configured:
        (tmp_path / "floe.jsonc").write_text('{"environments":{"portable":"es"}}')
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


def test_move_updates_closed_relative_reexports(lsp, tmp_path):
    (tmp_path / "sub").mkdir()
    dep = tmp_path / "dep.fl"
    source = "export let value = 1\n"
    dep.write_text(source)
    barrel = tmp_path / "barrel.fl"
    exported = 'export { value } from "./dep"\n'
    barrel.write_text(exported)
    open_and_diagnose(lsp, dep.as_uri(), source)
    response = lsp.wait_response(lsp.send("workspace/willRenameFiles", {"files": [
        {"oldUri": dep.as_uri(), "newUri": (tmp_path / "sub" / "dep.fl").as_uri()}
    ]}))
    assert apply_edits(exported, edits_for(response, barrel.as_uri())) == exported.replace('"./dep"', '"./sub/dep"')
    assert barrel.read_text() == exported
    response = lsp.wait_response(lsp.send("workspace/willRenameFiles", {"files": [
        {"oldUri": barrel.as_uri(), "newUri": (tmp_path / "sub" / "barrel.fl").as_uri()}
    ]}))
    assert apply_edits(exported, edits_for(response, barrel.as_uri())) == exported.replace('"./dep"', '"../dep"')


def test_move_keeps_floe_extension_when_elision_changes_classification(lsp, tmp_path):
    dep = tmp_path / "dep.fl"
    dep.write_text("export let value = 1\n")
    (tmp_path / "dep.ts").write_text('export const value = "foreign";\n')
    main = tmp_path / "main.fl"
    source = 'import { value } from "./dep"\nlet result = value\n'
    main.write_text(source)
    open_and_diagnose(lsp, main.as_uri(), source)
    response = lsp.wait_response(lsp.send("workspace/willRenameFiles", {"files": [
        {"oldUri": dep.as_uri(), "newUri": (tmp_path / "dep.ts.fl").as_uri()}
    ]}))
    assert apply_edits(source, edits_for(response, main.as_uri())) == source.replace('"./dep"', '"./dep.ts.fl"')


@pytest.mark.parametrize("aliased", [False, True])
def test_rename_follows_closed_reexport_chains_and_preserves_aliases(lsp, tmp_path, aliased):
    dep = tmp_path / "dep.fl"
    source = "export let value = 1\n"
    dep.write_text(source)
    barrel = tmp_path / "barrel.fl"
    exported = 'export { value' + (' as publicValue' if aliased else '') + ' } from "./dep"\n'
    barrel.write_text(exported)
    name = "publicValue" if aliased else "value"
    second = tmp_path / "second.fl"
    forwarded = f'export {{ {name} }} from "./barrel"\n'
    second.write_text(forwarded)
    main = tmp_path / "main.fl"
    consumer = f'import {{ {name} }} from "./second"\nlet result = {name}\n'
    main.write_text(consumer)
    open_and_diagnose(lsp, dep.as_uri(), source)
    response = lsp.rename(dep.as_uri(), *at(source, "value"), "fresh")
    assert apply_edits(source, edits_for(response, dep.as_uri())) == "export let fresh = 1\n"
    assert apply_edits(exported, edits_for(response, barrel.as_uri())) == exported.replace("value", "fresh")
    assert apply_edits(forwarded, edits_for(response, second.as_uri())) == (forwarded if aliased else forwarded.replace("value", "fresh"))
    assert apply_edits(consumer, edits_for(response, main.as_uri())) == (consumer if aliased else consumer.replace("value", "fresh"))
    assert barrel.read_text() == exported


def test_rename_rejects_ambiguous_reexport_binding(lsp, tmp_path):
    dep = tmp_path / "dep.fl"
    source = "export let value = 1\n"
    dep.write_text(source)
    (tmp_path / "other.fl").write_text("export let value = 2\n")
    (tmp_path / "barrel.fl").write_text('export { value } from "./dep"\nexport { value } from "./other"\n')
    open_and_diagnose(lsp, dep.as_uri(), source)
    response = lsp.rename(dep.as_uri(), *at(source, "value"), "fresh")
    assert response.get("result") is None


@pytest.mark.parametrize("aliased", [False, True])
def test_rename_from_barrel_consumer_resolves_origin_or_refuses_public_alias(lsp, tmp_path, aliased):
    dep = tmp_path / "dep.fl"
    declaration = "export let value = 1\n"
    dep.write_text(declaration)
    barrel = tmp_path / "barrel.fl"
    exported = 'export { value' + (' as publicValue' if aliased else '') + ' } from "./dep"\n'
    barrel.write_text(exported)
    name = "publicValue" if aliased else "value"
    main = tmp_path / "main.fl"
    source = f'import {{ {name} }} from "./barrel"\nlet result = {name}\n'
    main.write_text(source)
    open_and_diagnose(lsp, main.as_uri(), source)
    response = lsp.rename(main.as_uri(), *at(source, name, nth=1), "fresh")
    if aliased:
        assert response.get("result") is None
    else:
        assert apply_edits(declaration, edits_for(response, dep.as_uri())) == "export let fresh = 1\n"
        assert apply_edits(exported, edits_for(response, barrel.as_uri())) == exported.replace("value", "fresh")
        assert apply_edits(source, edits_for(response, main.as_uri())) == source.replace("value", "fresh")


@pytest.mark.parametrize("configured", [False, True])
@pytest.mark.parametrize("stale_javascript", [False, True])
@pytest.mark.parametrize("moved_name", ["main.fl", "source.ts"])
def test_move_preserves_runtime_javascript_spelling_for_typescript_source(
    lsp, tmp_path, configured, stale_javascript, moved_name
):
    if configured:
        (tmp_path / "floe.jsonc").write_text('{"runtime":"es"}')
    (tmp_path / "sub").mkdir()
    implementation = tmp_path / "source.ts"
    implementation.write_text("export const value: number = 42;\n")
    if stale_javascript:
        (tmp_path / "source.js").write_text('export const value = "stale";\n')
    main = tmp_path / "main.fl"
    source = 'import trusted { value } from "./source.js"\nlet result: number = value\n'
    main.write_text(source)
    open_and_diagnose(lsp, main.as_uri(), source)
    response = lsp.wait_response(lsp.send("workspace/willRenameFiles", {"files": [
        {"oldUri": (tmp_path / moved_name).as_uri(), "newUri": (tmp_path / "sub" / moved_name).as_uri()}
    ]}))
    spelling = "../source.js" if moved_name == "main.fl" else "./sub/source.js"
    assert apply_edits(source, edits_for(response, main.as_uri())) == source.replace("./source.js", spelling)
    assert main.read_text() == source
    assert not (tmp_path / "sub" / moved_name).exists()


@pytest.mark.parametrize("reexport", [False, True])
def test_directory_move_protects_stationary_foreign_target_from_floe_shadowing(
    lsp, tmp_path, reexport
):
    (tmp_path / "dep.ts").write_text("export const value: number = 42;\n")
    folder = tmp_path / "incoming"
    folder.mkdir()
    (folder / "index.fl").write_text('export let value = "shadow"\n')
    main = tmp_path / "main.fl"
    source = ('export { value } from "./dep"\n' if reexport else
              'import trusted { value } from "./dep"\nlet result: number = value\n')
    main.write_text(source)
    open_and_diagnose(lsp, main.as_uri(), source)
    response = lsp.wait_response(lsp.send("workspace/willRenameFiles", {"files": [
        {"oldUri": folder.as_uri(), "newUri": (tmp_path / "dep").as_uri()}
    ]}))
    assert apply_edits(source, edits_for(response, main.as_uri())) == source.replace('"./dep"', '"./dep.ts"')
    assert main.read_text() == source


@pytest.mark.parametrize("moved_name", ["value.js", "value.d.ts"])
def test_move_tracks_runtime_module_not_adjacent_declaration(lsp, tmp_path, moved_name):
    (tmp_path / "sub").mkdir()
    (tmp_path / "value.js").write_text("export const value = 42;\n")
    (tmp_path / "value.d.ts").write_text("export declare const value: number;\n")
    main = tmp_path / "main.fl"
    source = 'import trusted { value } from "./value.js"\nlet result: number = value\n'
    main.write_text(source)
    open_and_diagnose(lsp, main.as_uri(), source)
    response = lsp.wait_response(lsp.send("workspace/willRenameFiles", {"files": [
        {"oldUri": (tmp_path / moved_name).as_uri(), "newUri": (tmp_path / "sub" / moved_name).as_uri()}
    ]}))
    if moved_name == "value.d.ts":
        assert response["result"] is None
    else:
        assert apply_edits(source, edits_for(response, main.as_uri())) == source.replace("./value.js", "./sub/value.js")


def test_organize_imports_keeps_side_effect_order_barriers(lsp, tmp_path):
    for name in ("z-register", "a-consumer"):
        (tmp_path / f"{name}.js").write_text("export {};\n")
    for name in ("a", "z"):
        (tmp_path / f"{name}.fl").write_text(f"export let {name} = 1\n")
    uri = (tmp_path / "main.fl").as_uri()
    source = ('import "./z-register"\nimport "./a-consumer"\n'
              'import { z } from "./z"\nimport { a } from "./a"\n'
              'import "./z-register"\nlet result = z + a\n')
    open_and_diagnose(lsp, uri, source)
    params = {"textDocument": {"uri": uri}, "range": {"start": {"line": 0, "character": 0}, "end": {"line": 0, "character": 0}}, "context": {"diagnostics": [], "only": ["source.organizeImports"]}}
    action = lsp.wait_response(lsp.send("textDocument/codeAction", params))["result"][0]
    assert apply_edits(source, action["edit"]["changes"][uri]) == source.replace(
        'import { z } from "./z"\nimport { a } from "./a"',
        'import { a } from "./a"\nimport { z } from "./z"',
    )


@pytest.mark.parametrize("reexport", [False, True])
def test_move_rejects_javascript_runtime_shadowing(lsp, tmp_path, reexport):
    (tmp_path / "dep.js").write_text("export const value = 42;\n")
    (tmp_path / "dep.d.ts").write_text("export declare const value: number;\n")
    other = tmp_path / "other.fl"
    other.write_text('export let value = "different runtime"\n')
    main = tmp_path / "main.fl"
    source = ('export { value } from "./dep.js"\n' if reexport else
              'import trusted { value } from "./dep.js"\nlet result: number = value\n')
    main.write_text(source)
    open_and_diagnose(lsp, main.as_uri(), source)
    response = lsp.wait_response(lsp.send("workspace/willRenameFiles", {"files": [
        {"oldUri": other.as_uri(), "newUri": (tmp_path / "dep.fl").as_uri()}
    ]}))
    assert response["error"]["code"] == -32602
    assert "runtime module identity" in response["error"]["message"]
    assert main.read_text() == source
    assert other.exists()
    assert not (tmp_path / "dep.fl").exists()


@pytest.mark.parametrize("site", ["import", "use"])
def test_prepare_rename_resolves_closed_unaliased_dependency(lsp, tmp_path, site):
    dep = tmp_path / "dep.fl"
    exported = "export let value = 1\n"
    dep.write_text(exported)
    main = tmp_path / "main.fl"
    source = 'import { value } from "./dep"\nlet result = value\n'
    main.write_text(source)
    open_and_diagnose(lsp, main.as_uri(), source)
    line, column = (0, source.index("value")) if site == "import" else (1, len("let result = "))
    response = lsp.prepare_rename(main.as_uri(), line, column)
    assert response["result"] == {
        "start": {"line": line, "character": column},
        "end": {"line": line, "character": column + len("value")},
    }
    renamed = lsp.rename(main.as_uri(), line, column, "fresh")
    assert apply_edits(source, edits_for(renamed, main.as_uri())) == source.replace("value", "fresh")
    assert apply_edits(exported, edits_for(renamed, dep.as_uri())) == exported.replace("value", "fresh")


@pytest.mark.parametrize("reexport", [False, True])
def test_move_checks_runtime_target_without_editor_resolution(lsp, tmp_path, reexport):
    folder = tmp_path / "dep"
    folder.mkdir()
    (folder / "index.js").write_text("export const value = 42;\n")
    other = tmp_path / "other.fl"
    other.write_text('export let value = "different runtime"\n')
    main = tmp_path / "main.fl"
    source = ('export { value } from "./dep.js"\n' if reexport else
              'import trusted { value } from "./dep.js"\nlet result = value\n')
    main.write_text(source)
    open_and_diagnose(lsp, main.as_uri(), source)
    response = lsp.wait_response(lsp.send("workspace/willRenameFiles", {"files": [
        {"oldUri": other.as_uri(), "newUri": (tmp_path / "dep.fl").as_uri()}
    ]}))
    assert response["error"]["code"] == -32602
    assert "runtime module identity" in response["error"]["message"]
    assert main.read_text() == source
    assert other.exists()
    assert not (tmp_path / "dep.fl").exists()
