"""Generated capabilities retain their declaration and field source identities."""

import pytest

from .conftest import LspClient, at, completion_labels, def_locations, hover_text, open_and_diagnose, open_doc
from .test_rename import apply_edits, edits_for


@pytest.fixture
def lsp(request):
    client = LspClient(request.config.getoption("--tangi-bin"))
    client.initialize()
    yield client
    client.shutdown()


MODEL = """#[derive(Eq, Patch)]
#[patch(only: [name, active])]
export struct User {
    name: string,
    active: bool = true,
}
const user = User { name: "Ada" }
"""


@pytest.mark.parametrize("prefix,label", [("#[cla", "class"), ("#[sati", "satisfies"), ("#[opa", "opaque"), ("#[der", "derive"), ("#[derive(Pa", "Patch"), ("#[validate(fn(x) { true }, mes", "message")])
def test_attribute_completion(lsp, tmp_path, prefix, label):
    uri = (tmp_path / "attribute.tg").as_uri()
    open_doc(lsp, uri, prefix)
    assert label in completion_labels(lsp.completion(uri, 0, len(prefix)))


def test_removed_overload_attribute_is_not_suggested(lsp, tmp_path):
    uri = (tmp_path / "removed_overload.tg").as_uri()
    prefix = "#[over"
    open_doc(lsp, uri, prefix)
    assert "overload" not in completion_labels(lsp.completion(uri, 0, len(prefix)))


def test_attribute_hover_explains_presentation_only(lsp, tmp_path):
    uri = (tmp_path / "sensitive.tg").as_uri()
    source = "#[sensitive]\nexport brand Secret = string\n"
    open_doc(lsp, uri, source)
    text = hover_text(lsp.hover(uri, *at(source, "sensitive")))
    assert "presentation" in text and "serialization" in text, text


@pytest.mark.parametrize("suffix,expected,absent", [
    ("User.", {"Input", "Mutation", "Changes", "eq", "diff", "patch", "patchWithChanges"}, {"Patch"}),
    ("user.", {"name", "active", "eq", "diff", "patch", "patchWithChanges"}, {"Input", "Mutation", "Changes"}),
])
def test_generated_member_completion(lsp, tmp_path, suffix, expected, absent):
    uri = (tmp_path / "members.tg").as_uri()
    source = MODEL + suffix
    open_doc(lsp, uri, source)
    line, col = at(source, suffix, offset=len(suffix))
    labels = set(completion_labels(lsp.completion(uri, line, col)))
    assert expected <= labels, labels
    assert not absent & labels, labels


@pytest.mark.parametrize("expression,member", [
    ("user.eq(user)", "eq"), ("user.diff(user)", "diff"),
    ("user.patch({})", "patch"), ("user.patchWithChanges({})", "patchWithChanges"),
    ("User.Input", "Input"), ("User.Mutation", "Mutation"), ("User.Changes", "Changes"),
])
def test_generated_hover_and_origin(lsp, tmp_path, expression, member):
    uri = (tmp_path / "origin.tg").as_uri()
    source = MODEL + (f"type Shape = {expression}\n" if member in {"Input", "Mutation", "Changes"} else f"const result = {expression}\n")
    open_doc(lsp, uri, source)
    line, col = at(source, expression, offset=expression.index(member))
    text = hover_text(lsp.hover(uri, line, col))
    assert member in text and "User" in text, text
    locations = def_locations(lsp.goto_definition(uri, line, col))
    assert locations and locations[0]["uri"] == uri, locations
    assert locations[0]["range"]["start"]["line"] <= 2, locations
    # Generated names cannot be independently renamed away from the derive.
    assert lsp.prepare_rename(uri, line, col)["result"] is None


@pytest.mark.parametrize("key", ["only", "skip", "nested"])
def test_patch_list_navigation_and_rename(lsp, tmp_path, key):
    uri = (tmp_path / "fields.tg").as_uri()
    nested = key == "nested"
    source = ("#[derive(Patch)]\nstruct Child { count: number }\n" if nested else "")
    source += f"#[derive(Patch)]\n#[patch({key}: [value])]\nstruct Model {{ value: {'Child' if nested else 'number'} }}\n"
    open_doc(lsp, uri, source)
    position = at(source, "[value]", offset=1)
    locations = def_locations(lsp.goto_definition(uri, *position))
    declaration_line, _ = at(source, "value:")
    assert locations and locations[0]["range"]["start"]["line"] == declaration_line, locations
    assert "value" in hover_text(lsp.hover(uri, *position))
    refs = lsp.references(uri, *position)["result"]
    assert {ref["range"]["start"]["line"] for ref in refs} == {position[0], declaration_line}, refs
    response = lsp.rename(uri, *position, "renamed")
    assert apply_edits(source, edits_for(response, uri)) == source.replace("value", "renamed")


def test_brand_hover_and_constructor_definition(lsp, tmp_path):
    uri = (tmp_path / "brand.tg").as_uri()
    source = "export brand UserId = string\nconst id = UserId(\"42\")\n"
    assert not open_and_diagnose(lsp, uri, source).errors
    position = at(source, 'UserId("')
    assert "brand UserId = string" in hover_text(lsp.hover(uri, *position))
    locations = def_locations(lsp.goto_definition(uri, *position))
    assert locations and locations[0]["range"]["start"]["line"] == 0


def test_defaults_self_field_navigation(lsp, tmp_path):
    uri = (tmp_path / "defaults.tg").as_uri()
    source = "struct Range {\n    start: number = 1,\n    end: number = self.start + 1,\n}\nconst range = Range {}\n"
    assert not open_and_diagnose(lsp, uri, source).errors
    position = at(source, "self.start", offset=5)
    assert "number" in hover_text(lsp.hover(uri, *position))
    locations = def_locations(lsp.goto_definition(uri, *position))
    assert locations and locations[0]["range"]["start"]["line"] == 1, locations


def test_imported_generated_capabilities(lsp, tmp_path):
    producer = tmp_path / "model.tg"
    producer.write_text(MODEL)
    uri = (tmp_path / "consumer.tg").as_uri()
    source = 'import { User } from "./model"\nconst user = User { name: "Ada" }\nconst changes = user.diff(user)\nUser.\n'
    open_doc(lsp, uri, source)
    assert {"Input", "Mutation", "Changes", "eq", "diff", "patch", "patchWithChanges"} <= set(completion_labels(lsp.completion(uri, 3, 5)))
    position = at(source, "diff")
    locations = def_locations(lsp.goto_definition(uri, *position))
    assert locations and locations[0]["uri"] == producer.as_uri(), locations


@pytest.mark.parametrize("source,needle", [
    ("#[derive(Patch)]\n#[patch(only: [missing])]\nstruct User { name: string }\n", "missing"),
    ("#[inline]\nstruct User { name: string }\n", "inline"),
    ("#[derive(Unknown)]\nstruct User { name: string }\n", "Unknown"),
])
def test_invalid_attributes_are_diagnosed(lsp, tmp_path, source, needle):
    uri = (tmp_path / "invalid.tg").as_uri()
    errors = open_and_diagnose(lsp, uri, source).errors
    assert any(needle.lower() in error["message"].lower() for error in errors), errors


def test_patch_list_field_completion(lsp, tmp_path):
    uri = (tmp_path / "patch_completion.tg").as_uri()
    open_doc(lsp, uri, MODEL)
    position = at(MODEL, "[name", offset=3)
    assert "name" in completion_labels(lsp.completion(uri, *position))


def test_brand_literal_completion(lsp, tmp_path):
    uri = (tmp_path / "literal.tg").as_uri()
    source = "brand UserId = string\nUserId.lit"
    open_doc(lsp, uri, source)
    assert "literal" in completion_labels(lsp.completion(uri, 1, len("UserId.lit")))
