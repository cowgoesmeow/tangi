"""Conditional expressions through the editor protocol, including partial edits."""

import pytest

from .conftest import (
    URI,
    at,
    completion_labels,
    def_locations,
    diag_errors,
    hover_text,
    open_doc,
)


SOURCE = """\
const ready = true
const laterFlag = false
const fallback = "waiting"
const label = if ready {
    const local = "ready"
    local
} else if laterFlag {
    const local = "later"
    local
} else {
    fallback
}
const result = label
"""


def test_conditional_types_and_branch_navigation(lsp):
    result = open_doc(lsp, URI, SOURCE)
    assert result.errors == [], result.errors
    for name in ["label", "result"]:
        text = hover_text(lsp.hover(URI, *at(SOURCE, name)))
        assert text is not None and f'const {name}: "ready" | "later" | "waiting"' in text, text
    for target, occurrence, declaration in [
        ("ready", 1, 0),
        ("laterFlag", 1, 0),
        ("local", 1, 0),
        ("local", 3, 2),
        ("fallback", 1, 0),
    ]:
        locations = def_locations(
            lsp.goto_definition(URI, *at(SOURCE, target, nth=occurrence))
        )
        line, character = at(SOURCE, target, nth=declaration)
        assert any(
            location["uri"] == URI
            and location["range"]["start"]["line"] == line
            and location["range"]["start"]["character"] <= character
            and (location["range"]["end"]["line"], location["range"]["end"]["character"])
            >= (line, character + len(target))
            for location in locations
        ), locations
        text = hover_text(lsp.hover(URI, *at(SOURCE, target, nth=occurrence)))
        expected = {
            "ready": "true",
            "laterFlag": "false",
            "fallback": '"waiting"',
            "local": '"ready"' if declaration == 0 else '"later"',
        }[target]
        assert text is not None and expected in text, text


@pytest.mark.parametrize(
    "source,keyword",
    [
        ("const result = i", "if"),
        ('const result = if true { "yes" } el', "else"),
    ],
)
def test_conditional_keyword_completion_during_edit(lsp, source, keyword):
    open_doc(lsp, URI, source)
    labels = completion_labels(lsp.completion(URI, 0, len(source)))
    assert keyword in labels, labels


@pytest.mark.parametrize(
    "source,offending",
    [
        ('const result = if 42 { "yes" } else { "no" }\n', "42"),
        ('const result = if true { 1 } else { "no" }\n', '"no"'),
        ('const result = if true { 1 } else if 42 { 2 } else { 3 }\n', "42"),
        ('const result = if true { 1 } else if false { 2 } else { "bad" }\n', '"bad"'),
        ('else { "no" }\n', "else"),
    ],
)
def test_conditional_diagnostics_use_source_ranges(lsp, source, offending):
    result = open_doc(lsp, URI, source)
    assert result.errors, result.all
    line, character = at(source, offending)
    assert any(
        error["range"]["start"]["line"] == line
        and error["range"]["start"]["character"] <= character
        and error["range"]["end"]["character"] >= character
        for error in result.errors
    ), result.errors


def test_conditional_branch_diagnostic_is_not_a_match_error(lsp):
    source = 'const result = if true { 1 } else if false { 2 } else { "bad" }\n'
    result = open_doc(lsp, URI, source)
    assert any("if branches" in error["message"] for error in result.errors), result.errors
    assert all("match arms" not in error["message"] for error in result.errors), result.errors


def test_conditional_requires_final_else(lsp):
    source = 'const result = if true { "yes" } else if false { "no" }\n'
    result = open_doc(lsp, URI, source)
    assert result.errors, result.all
    assert any("else" in error["message"] for error in result.errors), result.errors


def test_incomplete_conditional_recovers_after_document_change(lsp):
    incomplete = 'const result = if true { "yes" } else {\n'
    result = open_doc(lsp, URI, incomplete)
    assert result.errors, result.all
    repaired = incomplete + '    "no"\n}\nconst after = result\n'
    lsp.drop_notifications("textDocument/publishDiagnostics")
    lsp.send(
        "textDocument/didChange",
        {
            "textDocument": {"uri": URI, "version": 2},
            "contentChanges": [{"text": repaired}],
        },
        notification=True,
    )
    notifications = lsp.collect_notifications(
        "textDocument/publishDiagnostics", uri=URI
    )
    assert notifications, "No diagnostics published after repairing conditional"
    assert diag_errors(notifications) == [], notifications
    text = hover_text(lsp.hover(URI, *at(repaired, "after")))
    assert text is not None and '"yes" | "no"' in text, text
    locations = def_locations(lsp.goto_definition(URI, *at(repaired, "result", nth=1)))
    assert any(location["range"]["start"]["line"] == 0 for location in locations), locations
