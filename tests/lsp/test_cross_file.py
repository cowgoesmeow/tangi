"""Tests for cross-file LSP features (multiple documents open)."""

import pytest

from .conftest import LspClient, at, def_locations, completion_labels, result_list, open_doc


URI_A = "file:///tmp/types.tg"
URI_B = "file:///tmp/main.tg"

TYPES_SRC = 'export enum Color { Red, Green, Blue, }\nexport fn makeRed(): Color { Red }\n'
MAIN_SRC = 'import { Color, makeRed } from "./types"\nconst c = makeRed()\n'


def _open_both(lsp):
    open_doc(lsp, URI_A, TYPES_SRC)
    open_doc(lsp, URI_B, MAIN_SRC)


class TestCrossFile:
    def test_references_across_files(self, lsp):
        _open_both(lsp)
        line, col = at(TYPES_SRC, "makeRed")
        refs = result_list(lsp.references(URI_A, line, col))
        assert len(refs) >= 2, f"Got {len(refs)} refs"

    def test_references_include_other_file(self, lsp):
        _open_both(lsp)
        line, col = at(TYPES_SRC, "makeRed")
        refs = result_list(lsp.references(URI_A, line, col))
        cross_file = [r for r in refs if r.get("uri") != URI_A]
        assert len(cross_file) > 0, "No cross-file refs found"

    def test_goto_def_across_files(self, lsp):
        _open_both(lsp)
        locs = def_locations(lsp.goto_definition(URI_B, 1, 10))
        assert len(locs) > 0

    def test_goto_def_points_to_types_file(self, lsp):
        _open_both(lsp)
        locs = def_locations(lsp.goto_definition(URI_B, 1, 10))
        assert locs
        target_uri = locs[0].get("uri", "")
        assert "types" in target_uri, f"Target: {target_uri}"

    def test_completion_shows_cross_file_symbols(self, lsp):
        open_doc(lsp, URI_A, TYPES_SRC)
        new_main = 'import { Color, makeRed } from "./types"\nconst c = makeRed()\nmake\n'
        open_doc(lsp, URI_B, new_main)
        labels = completion_labels(lsp.completion(URI_B, 2, 4))
        assert "makeRed" in labels, f"Labels: {labels[:10]}"

    def test_imported_generic_identity_nested_constructor(self, lsp):
        open_doc(
            lsp,
            URI_A,
            "export fn identity<T>(value: T): T { value }\n",
        )
        result = open_doc(
            lsp,
            URI_B,
            'import { identity as id } from "./types"\n'
            "enum Count { Count(number), }\n"
            "export fn inferred(n: number): Count { Count(id(n)) }\n"
            "export fn explicit(n: number): Count { Count(id<number>(n)) }\n"
            'export fn text(): string { id("hello") }\n',
        )
        assert result.errors == [], result.errors

    def test_imported_generic_identity_checks_explicit_type_argument(self, lsp):
        open_doc(
            lsp,
            URI_A,
            "export fn identity<T>(value: T): T { value }\n",
        )
        result = open_doc(
            lsp,
            URI_B,
            'import { identity } from "./types"\n'
            'export fn wrong(): string { identity<string>(1) }\n',
        )
        assert any(error.get("code") == "E001" for error in result.errors), result.errors


class TestReferenceBindingIdentity:
    @pytest.fixture
    def lsp(self, request):
        # Workspace rename checks every open document, including unrelated buffers.
        client = LspClient(request.config.getoption("--tangi-bin"))
        client.initialize()
        yield client
        client.shutdown()

    def test_unrelated_open_definition_is_not_a_reference(self, lsp):
        source = "export fn shared(): number { 1 }\nconst result = shared()\n"
        other_uri = "file:///tmp/unrelated.tg"
        open_doc(lsp, URI_A, source)
        open_doc(lsp, other_uri, source)
        line, col = at(source, "shared")
        refs = result_list(lsp.references(URI_A, line, col))
        assert len(refs) == 2
        assert {ref["uri"] for ref in refs} == {URI_A}
        changes = lsp.rename(URI_A, line, col, "renamed")["result"]["changes"]
        assert set(changes) == {URI_A}

    def test_alias_references_follow_import_not_same_named_open_symbol(self, lsp):
        exported = "export fn original(): number { 1 }\n"
        imported = 'import { original as local } from "./types"\nconst result = local()\n'
        unrelated_uri = "file:///tmp/unrelated.tg"
        open_doc(lsp, URI_A, exported)
        open_doc(lsp, URI_B, imported)
        open_doc(lsp, unrelated_uri, "export fn local(): number { 2 }\n")
        line, col = at(imported, "local", nth=1)
        refs = result_list(lsp.references(URI_B, line, col))
        assert {ref["uri"] for ref in refs} == {URI_A, URI_B}
        assert len(refs) == 3

    def test_renaming_export_preserves_explicit_alias(self, lsp):
        from .test_rename import apply_edits, edits_for

        exported = "export fn original(): number { 1 }\n"
        imported = 'import { original as local } from "./types"\nconst result = local()\n'
        open_doc(lsp, URI_A, exported)
        open_doc(lsp, URI_B, imported)
        line, col = at(exported, "original")
        response = lsp.rename(URI_A, line, col, "renamed")
        assert apply_edits(exported, edits_for(response, URI_A)) == exported.replace("original", "renamed")
        assert apply_edits(imported, edits_for(response, URI_B)) == imported.replace("original", "renamed")

    def test_renaming_alias_is_local_to_importer(self, lsp):
        from .test_rename import apply_edits, edits_for

        exported = "export fn original(): number { 1 }\n"
        imported = 'import { original as local } from "./types"\nconst result = local()\n'
        open_doc(lsp, URI_A, exported)
        open_doc(lsp, URI_B, imported)
        line, col = at(imported, "local", nth=1)
        response = lsp.rename(URI_B, line, col, "alias")
        assert edits_for(response, URI_A) == []
        assert apply_edits(imported, edits_for(response, URI_B)) == imported.replace("local", "alias")

    def test_renaming_original_import_token_preserves_alias(self, lsp):
        from .test_rename import apply_edits, edits_for

        exported = "export fn original(): number { 1 }\n"
        imported = 'import { original as local } from "./types"\nconst result = local()\n'
        open_doc(lsp, URI_A, exported)
        open_doc(lsp, URI_B, imported)
        line, col = at(imported, "original")
        response = lsp.rename(URI_B, line, col, "renamed")
        assert apply_edits(exported, edits_for(response, URI_A)) == exported.replace("original", "renamed")
        assert apply_edits(imported, edits_for(response, URI_B)) == imported.replace("original", "renamed")

    def test_importers_of_different_same_named_exports_are_separate(self, lsp):
        source = "export fn shared(): number { 1 }\n"
        importer = 'import { shared } from "./types"\nconst result = shared()\n'
        other_uri = "file:///tmp/other.tg"
        other_main_uri = "file:///tmp/other_main.tg"
        open_doc(lsp, URI_A, source)
        open_doc(lsp, other_uri, source)
        open_doc(lsp, URI_B, importer)
        open_doc(lsp, other_main_uri, importer.replace("./types", "./other"))
        line, col = at(importer, "shared", nth=1)
        refs = result_list(lsp.references(URI_B, line, col))
        assert len(refs) == 3
        assert {ref["uri"] for ref in refs} == {URI_A, URI_B}
        changes = lsp.rename(URI_B, line, col, "renamed")["result"]["changes"]
        assert set(changes) == {URI_A, URI_B}

    def test_unresolved_export_does_not_rename_alias(self, lsp):
        source = 'import { missing as local } from "./absent"\nconst result = local()\n'
        open_doc(lsp, URI_B, source)
        line, col = at(source, "missing")
        assert lsp.rename(URI_B, line, col, "renamed")["result"] is None


def test_definition_finds_exported_async_binding(lsp, tmp_path):
    target = tmp_path / "worker.tg"
    target.write_text(
        '// export async fn fetch(): number { 0 }\n'
        'export async fn fetchExtra(): number { 0 }\n'
        'export async fn fetch(): number { 42 }\n'
    )
    source = 'import { fetch as load } from "./worker"\nconst result = load()\n'
    uri = (tmp_path / "main.tg").as_uri()
    open_doc(lsp, uri, source)
    for occurrence in (0, 1):
        locations = def_locations(lsp.goto_definition(uri, *at(source, "load", nth=occurrence)))
        assert locations == [{"uri": target.as_uri(), "range": {
            "start": {"line": 2, "character": 16},
            "end": {"line": 2, "character": 21},
        }}]
