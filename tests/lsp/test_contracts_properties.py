"""Contracts and typed properties retain editor types, scopes and source navigation."""

import pytest

from .conftest import URI, at, completion_labels, def_locations, hover_text, open_doc


SOURCE = '''type Visibility = { showEmail: boolean }
type VisibilityPatch = { showEmail: Option<boolean> }
fn updateVisibility(current: Visibility, patch: VisibilityPatch): Visibility
  requires current.showEmail == true
  ensures patch.showEmail == None implies result.showEmail == current.showEmail
  invariant current.showEmail == true
{ current }
property "updating twice is idempotent" (initial: Visibility, change: VisibilityPatch,) {
  const once = updateVisibility(initial, change)
  const twice = updateVisibility(once, change)
  assert once == twice
}
const outside = true
'''


def test_contract_and_property_types_and_navigation(lsp):
    result = open_doc(lsp, URI, SOURCE)
    assert result.errors == [], result.errors
    for name, occurrence, expected in [
        ("current", 1, "showEmail: boolean"),
        ("patch", 1, "Option<boolean>"),
        ("result", 0, "showEmail: boolean"),
        ("showEmail", 4, "boolean"),
        ("initial", 1, "showEmail: boolean"),
        ("change", 1, "Option<boolean>"),
        ("once", 2, "showEmail: boolean"),
    ]:
        text = hover_text(lsp.hover(URI, *at(SOURCE, name, nth=occurrence)))
        assert text is not None and expected in text, (name, text)
    for name, occurrence, declaration in [
        ("current", 1, 0),
        ("current", 2, 0),
        ("patch", 1, 0),
        ("initial", 1, 0),
        ("change", 2, 0),
        ("once", 2, 0),
        ("updateVisibility", 1, 0),
    ]:
        locations = def_locations(lsp.goto_definition(URI, *at(SOURCE, name, nth=occurrence)))
        line, character = at(SOURCE, name, nth=declaration)
        assert any(
            location["uri"] == URI
            and location["range"]["start"]["line"] == line
            and location["range"]["start"]["character"] <= character
            and (location["range"]["end"]["line"], location["range"]["end"]["character"])
            >= (line, character + len(name))
            for location in locations
        ), (name, locations)
    locations = def_locations(lsp.goto_definition(URI, *at(SOURCE, "result")))
    assert lsp.prepare_rename(URI, *at(SOURCE, "result"))["result"] is None
    assert lsp.rename(URI, *at(SOURCE, "result"), "answer")["result"] is None
    assert any(location["uri"] == URI and location["range"]["start"]["line"] == 2 for location in locations), locations
    locations = def_locations(lsp.goto_definition(URI, *at(SOURCE, "showEmail", nth=4)))
    assert any(location["uri"] == URI and location["range"]["start"]["line"] == 0 for location in locations), locations


def test_contract_and_property_completion_scopes(lsp):
    open_doc(lsp, URI, SOURCE)
    labels = completion_labels(lsp.completion(URI, *at(SOURCE, "result")))
    assert {"result", "current", "patch"} <= set(labels), labels
    for name, occurrence in [("current", 1), ("current", 3), ("current", 4)]:
        labels = completion_labels(lsp.completion(URI, *at(SOURCE, name, nth=occurrence)))
        assert "result" not in labels, labels
    labels = completion_labels(lsp.completion(URI, *at(SOURCE, "twice", nth=2)))
    assert {"initial", "change", "once", "twice"} <= set(labels), labels
    labels = completion_labels(lsp.completion(URI, *at(SOURCE, "outside")))
    assert not {"initial", "change", "once", "twice", "current", "patch", "result"} & set(labels), labels


@pytest.mark.parametrize("receiver", ["current", "result"])
def test_contract_field_completion(lsp, receiver):
    source = f'''type Visibility = {{ showEmail: boolean, showPhone: boolean }}
fn identity(current: Visibility): Visibility
ensures {receiver}.showEmail == true
{{ current }}
'''
    open_doc(lsp, URI, source)
    labels = completion_labels(lsp.completion(URI, *at(source, f"{receiver}.showEmail", offset=len(receiver) + 1)))
    assert {"showEmail", "showPhone"} <= set(labels), labels


@pytest.mark.parametrize("source,keyword", [
    ("fn identity(value: number): number req", "requires"),
    ("fn identity(value: number): number ens", "ensures"),
    ("fn identity(value: number): number inv", "invariant"),
    ("prop", "property"),
    ("const condition = true imp", "implies"),
])
def test_contract_keyword_completion_during_edit(lsp, source, keyword):
    open_doc(lsp, URI, source)
    labels = completion_labels(lsp.completion(URI, 0, len(source)))
    assert keyword in labels, labels


@pytest.mark.parametrize("source,line,message", [
    ("fn bad(value: number): number\nrequires value\n{ value }", 1, "boolean"),
    ("fn bad(value: number): number\nensures result\n{ value }", 1, "boolean"),
    ("fn bad(value: number): number\ninvariant result == value\n{ value }", 1, "result"),
    ('property "typed" (sample: number,) {\nassert sample\n}', 1, "boolean"),
    ('property "scope" (sample: number,) { assert true }\nconst outside = sample', 1, "sample"),
])
def test_contract_and_property_diagnostics(lsp, source, line, message):
    result = open_doc(lsp, URI, source)
    assert any(
        error["range"]["start"]["line"] == line and message in error["message"]
        for error in result.errors
    ), result.all


def test_contract_contextual_words_remain_names(lsp):
    source = '''fn invariant(implies: boolean): boolean { implies }
const requires = true
const ensures = invariant(requires)
const property = ensures
'''
    result = open_doc(lsp, URI, source)
    assert result.errors == [], result.errors
    locations = def_locations(lsp.goto_definition(URI, *at(source, "requires", nth=1)))
    assert any(location["range"]["start"]["line"] == 1 for location in locations), locations
