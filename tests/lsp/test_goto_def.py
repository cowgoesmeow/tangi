"""Tests for textDocument/definition."""

import pytest

from .conftest import URI, at, def_locations, open_doc
from . import fixtures as F


class TestGotoDefBasic:
    def test_fn_usage_to_definition(self, lsp):
        open_doc(lsp, URI,F.GOTO_DEF)
        locs = def_locations(lsp.goto_definition(URI, 4, 15))
        assert len(locs) > 0

    def test_fn_jumps_to_correct_line(self, lsp):
        open_doc(lsp, URI,F.GOTO_DEF)
        locs = def_locations(lsp.goto_definition(URI, 4, 15))
        assert locs
        target_line = locs[0].get("range", {}).get("start", {}).get("line", -1)
        assert target_line == 0, f"Expected line 0, got {target_line}"

    def test_type_usage_to_definition(self, lsp):
        open_doc(lsp, URI,F.TYPES + "\nfn pick(c: Color) -> string { \"ok\" }\n")
        locs = def_locations(lsp.goto_definition(URI, 12, 11))
        assert len(locs) > 0

    def test_keyword_returns_empty(self, lsp):
        open_doc(lsp, URI,F.SIMPLE)
        locs = def_locations(lsp.goto_definition(URI, 0, 1))  # "const"
        assert len(locs) == 0


class TestGotoDefTaggedTemplate:
    def test_tag_jumps_to_fn(self, lsp):
        open_doc(lsp, URI, F.TAGGED_TEMPLATE)
        # `sql` in `sql`select ...`` is at line 5, column 10
        locs = def_locations(lsp.goto_definition(URI, 5, 10))
        assert len(locs) > 0, "expected tag identifier to resolve to its definition"


class TestGotoDefAdvanced:
    def test_union_variant_in_match(self, lsp):
        open_doc(lsp, URI,F.TYPES)
        locs = def_locations(lsp.goto_definition(URI, 6, 8))  # "Red" in match
        assert len(locs) > 0

    def test_const_variable_usage(self, lsp):
        open_doc(lsp, URI,F.MULTIPLE_FNS)
        locs = def_locations(lsp.goto_definition(URI, 5, 15))  # "a" in second(a)
        assert len(locs) > 0

    @pytest.mark.parametrize(
        "char,name",
        [(10, "first"), (16, "second"), (23, "third")],
    )
    def test_fn_in_nested_call(self, lsp, char, name):
        open_doc(lsp, URI,F.MULTIPLE_FNS)
        # line 7: d = first(second(third(0)))
        locs = def_locations(lsp.goto_definition(URI, 7, char))
        assert len(locs) > 0, f"Expected goto def for {name}"

    def test_type_in_parameter(self, lsp):
        open_doc(lsp, URI,F.RECORD_SPREAD)
        locs = def_locations(lsp.goto_definition(URI, 6, 21))  # User in parameter
        assert len(locs) > 0

    def test_type_in_return_annotation(self, lsp):
        open_doc(lsp, URI,F.RECORD_SPREAD)
        locs = def_locations(lsp.goto_definition(URI, 6, 47))  # -> User
        assert len(locs) > 0


class TestGotoDefQualifiedVariant:
    def test_type_name(self, lsp):
        open_doc(lsp, URI,F.QUALIFIED_VARIANT)
        locs = def_locations(lsp.goto_definition(URI, 3, 11))
        assert len(locs) > 0


class TestGotoDefDefaultExport:
    """#1297: clicking the identifier in `export default foo` should jump to
    the `let foo = ...` declaration."""

    SRC = (
        'let app = 42\n'
        'export default app\n'
    )

    def test_default_export_jumps_to_binding(self, lsp):
        open_doc(lsp, URI, self.SRC)
        line, col = at(self.SRC, "app", nth=1)
        locs = def_locations(lsp.goto_definition(URI, line, col + 1))
        assert len(locs) > 0, "Expected goto-def from default export to resolve"
        target_line = locs[0].get("range", {}).get("start", {}).get("line", -1)
        assert target_line == 0, f"Expected jump to line 0 (the `let app` binding), got {target_line}"


class TestLiveImportedDefinitions:
    def test_unsaved_import_target_and_alias(self, lsp, tmp_path):
        from .conftest import hover_text

        target = tmp_path / "live.fl"
        target.write_text("export let original() -> number = { 1 }\n")
        target_uri = target.as_uri()
        source_uri = (tmp_path / "main.fl").as_uri()
        open_doc(lsp, target_uri, '\n\nexport let original() -> string = { "unsaved" }\n')
        source = 'import { original as renamed } from "./live"\nlet result = renamed()\n'
        open_doc(lsp, source_uri, source)
        locations = def_locations(lsp.goto_definition(source_uri, 1, 15))
        assert locations and locations[0]["uri"] == target_uri
        assert locations[0]["range"]["start"]["line"] == 2
        text = hover_text(lsp.hover(source_uri, 1, 15))
        assert text and "string" in text

    def test_definition_after_astral_character(self, lsp):
        source = 'let answer() -> number = { 42 }\nlet result = ["😀", answer()]\n'
        open_doc(lsp, URI, source)
        line = source.splitlines()[1]
        column = len(line[:line.index("answer")].encode("utf-16-le")) // 2 + 1
        locations = def_locations(lsp.goto_definition(URI, 1, column))
        assert locations and locations[0]["range"]["start"]["line"] == 0

    def test_unimported_name_does_not_jump_to_unrelated_buffer(self, lsp, tmp_path):
        open_doc(lsp, (tmp_path / "unrelated.fl").as_uri(), "let absent() -> number = { 1 }\n")
        source_uri = (tmp_path / "isolated.fl").as_uri()
        open_doc(lsp, source_uri, "let result = absent()\n")
        assert not def_locations(lsp.goto_definition(source_uri, 0, 15))

    def test_new_unsaved_import_target(self, lsp, tmp_path):
        target_uri = (tmp_path / "new.fl").as_uri()
        source_uri = (tmp_path / "consumer.fl").as_uri()
        open_doc(lsp, target_uri, "\nexport let fresh() -> number = { 42 }\n")
        open_doc(lsp, source_uri, 'import { fresh } from "./new"\nlet result = fresh()\n')
        locations = def_locations(lsp.goto_definition(source_uri, 1, 15))
        assert locations and locations[0]["uri"] == target_uri
        assert locations[0]["range"]["start"]["line"] == 1
