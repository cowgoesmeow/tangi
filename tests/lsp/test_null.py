"""Null and nullable types through real language-server requests."""

import pytest

from .conftest import URI, at, completion_labels, hover_text, open_and_diagnose, open_doc


def test_nullable_values_and_option_conversion_diagnostics(lsp):
    source = '''export fn roundTrip(value: string | null): string | null {
    Option.toNullable(Option.fromNullable(value))
}
export const presentNull: Option<null> = Some(null)
export fn classify(value: string | null): boolean {
    match value { null -> true, _ -> false }
}
'''
    assert not open_and_diagnose(lsp, URI, source).errors


def test_null_literal_and_pattern_hover(lsp):
    source = '''const empty = null
export fn classify(value: string | null): boolean {
    match value { null -> true, _ -> false }
}
'''
    open_doc(lsp, URI, source)
    literal = hover_text(lsp.hover(URI, 0, 15))
    pattern = hover_text(lsp.hover(URI, 2, 19))
    assert literal is not None and "null" in literal, literal
    assert pattern is not None and "null" in pattern, pattern


@pytest.mark.parametrize("prefix,label", [
    ("nu", "null"),
    ("Option.fromN", "fromNullable"),
    ("Option.toN", "toNullable"),
    ('Option.fromNullable("x") |> Option.toN', "toNullable"),
])
def test_null_and_conversion_completion(lsp, prefix, label):
    line = f"const value = {prefix}"
    open_doc(lsp, URI, line + "\n")
    labels = completion_labels(lsp.completion(URI, 0, len(line)))
    assert label in labels, labels


def test_nullable_parameter_hover_preserves_null(lsp):
    source = 'export fn accept(value: string | null): string | null { value }\n'
    open_doc(lsp, URI, source)
    result = hover_text(lsp.hover(URI, *at(source, "accept")))
    assert result is not None and "string" in result and "null" in result, result


def test_null_is_not_implicit_option_absence(lsp):
    source = 'export const absent: Option<string> = null\n'
    assert open_and_diagnose(lsp, URI, source).errors
