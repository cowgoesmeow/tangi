"""Loop diagnostics and value navigation use the checked source tree."""

import pytest

from .conftest import hover_text, open_and_diagnose


def test_loop_value_hover_and_break_payload_navigation(lsp, tmp_path):
    uri = (tmp_path / "loop-value.tg").as_uri()
    source = """export fn threshold(points: number): number {
    let level = 0
    while level < points { level = level + 1 }
    const result = loop { break level }
    result
}
"""
    diagnostics = open_and_diagnose(lsp, uri, source)
    assert not diagnostics.errors, diagnostics.errors
    hover = hover_text(lsp.hover(uri, 4, 6))
    assert hover and "number" in hover, hover
    reference = source.splitlines()[3].index("level")
    definition = lsp.goto_definition(uri, 3, reference)
    result = definition.get("result") if definition else None
    if isinstance(result, list):
        result = result[0] if result else None
    assert result and result["uri"] == uri, definition
    assert result["range"]["start"]["line"] == 1, definition


@pytest.mark.parametrize("body,message", [
    ("break", "enclosing loop"),
    ("continue", "enclosing loop"),
    ("while true { break 1 }", "only `loop`"),
    ("while 1 { break }", "while condition must be boolean"),
    ("loop { const callback = () => { continue }\n break }", "enclosing loop"),
])
def test_loop_control_errors_are_editor_diagnostics(lsp, tmp_path, body, message):
    uri = (tmp_path / "loop-error.tg").as_uri()
    diagnostics = open_and_diagnose(lsp, uri, f"export fn run(): () {{ {body} }}\n")
    assert any(message in error["message"] for error in diagnostics.errors), diagnostics.errors
    lsp.send("textDocument/didClose", {"textDocument": {"uri": uri}}, notification=True)
