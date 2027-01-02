"""Nominal inherent methods stay owner-scoped in editor queries."""

import pytest

from .conftest import URI, completion_labels, def_locations, hover_text, open_doc


DECLARATIONS = """struct Box<T> { value: T }
impl Box<T> {
    fn get(self): T { self.value }
    fn map<U>(self, f: (T) -> U): Box<U> { Box { value: f(self.value) } }
    fn new(value: T): Box<T> { Box { value } }
}
struct Other { value: string }
impl Other {
    fn get(self): string { self.value }
    fn unrelated(self): string { self.value }
}
"""
BINDING = "const box = Box { value: 42 }\n"


def position(source, needle):
    offset = source.rindex(needle)
    return source[:offset].count("\n"), offset - source.rfind("\n", 0, offset) - 1


@pytest.mark.parametrize("expression,method,line", [
    ("box.get()", "get", 2),
    ("box |> get", "get", 2),
    ("Box.get(box)", "get", 2),
    ("Box.new(42)", "new", 4),
    ("box.map((value) => value + 1)", "map", 3),
])
def test_generic_method_hover_and_definition(lsp, expression, method, line):
    source = DECLARATIONS + BINDING + "const result = " + expression + "\n"
    open_doc(lsp, URI, source)
    cursor = position(source, method)
    hover = hover_text(lsp.hover(URI, *cursor))
    signature = "map<U>" if method == "map" else method
    assert hover and f"fn {signature}(" in hover and "Box<T>" in hover, hover
    locations = def_locations(lsp.goto_definition(URI, *cursor))
    assert locations and locations[0]["range"]["start"]["line"] == line, locations


@pytest.mark.parametrize("expression,included,excluded", [
    ("box.", {"get", "map", "value"}, {"new", "unrelated"}),
    ("Box.", {"get", "map", "new"}, {"unrelated"}),
    ("box |> ", {"get", "map"}, {"new", "unrelated"}),
    ("", {"box"}, {"get", "map", "new", "unrelated"}),
])
def test_generic_method_completion_scope(lsp, expression, included, excluded):
    source = DECLARATIONS + BINDING + expression
    open_doc(lsp, URI, source)
    line = source.count("\n")
    column = len(source.rsplit("\n", 1)[-1])
    labels = set(completion_labels(lsp.completion(URI, line, column)))
    assert included <= labels, labels
    assert not excluded & labels, labels


def test_unqualified_method_does_not_resolve(lsp):
    source = DECLARATIONS + BINDING + "const result = get(box)\n"
    open_doc(lsp, URI, source)
    cursor = position(source, "get")
    assert not def_locations(lsp.goto_definition(URI, *cursor))
    hover = hover_text(lsp.hover(URI, *cursor))
    assert not hover or "fn get(self:" not in hover, hover


def test_local_function_wins_over_pipe_method(lsp):
    source = DECLARATIONS + BINDING + "fn get(value: Box<number>): string { \"local\" }\nconst result = box |> get\n"
    open_doc(lsp, URI, source)
    cursor = position(source, "get")
    hover = hover_text(lsp.hover(URI, *cursor))
    assert hover and "string" in hover and "self:" not in hover, hover
    locations = def_locations(lsp.goto_definition(URI, *cursor))
    assert locations[0]["range"]["start"]["line"] == DECLARATIONS.count("\n") + 1


def test_imported_generic_methods(lsp, tmp_path):
    module = tmp_path / "box.tg"
    module.write_text(DECLARATIONS.replace("struct Box", "export struct Box", 1).replace("impl Box", "export impl Box", 1))
    uri = (tmp_path / "main.tg").as_uri()
    source = 'import { Box } from "./box"\nconst box = Box.new(42)\nconst value = box |> get\n'
    open_doc(lsp, uri, source)
    for method, line in [("new", 4), ("get", 2)]:
        cursor = position(source, method)
        hover = hover_text(lsp.hover(uri, *cursor))
        assert hover and f"fn {method}(" in hover, hover
        locations = def_locations(lsp.goto_definition(uri, *cursor))
        assert locations and locations[0]["uri"] == module.as_uri(), locations
        assert locations[0]["range"]["start"]["line"] == line
    source += "box."
    open_doc(lsp, uri, source)
    labels = set(completion_labels(lsp.completion(uri, 3, 4)))
    assert {"get", "map"} <= labels and "new" not in labels, labels


def test_number_callback_member_completion(lsp):
    source = "const count = 42\nconst value = count.toS"
    open_doc(lsp, URI, source)
    assert "toString" in completion_labels(lsp.completion(URI, 1, len("const value = count.toS")))


@pytest.mark.parametrize("expression,argument,active", [
    ("box.map((x) => x)", "(x)", 1),
    ("Box.get(box)", "box)", 0),
    ("Box.new(29)", "29)", 0),
])
def test_signature_help_counts_only_implicit_receivers(lsp, expression, argument, active):
    source = DECLARATIONS + BINDING + "const result = " + expression
    open_doc(lsp, URI, source)
    line, character = position(source, argument)
    request = lsp.send("textDocument/signatureHelp", {
        "textDocument": {"uri": URI},
        "position": {"line": line, "character": character},
    })
    help_info = lsp.wait_response(request)["result"]
    assert help_info and help_info["activeParameter"] == active, help_info
    assert "Box<T>" in help_info["signatures"][0]["label"]
