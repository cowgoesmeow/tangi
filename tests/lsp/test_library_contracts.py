"""Library boundary signatures and callback inference seen by consumers."""

from .conftest import URI, at, hover_text, open_doc


def test_stdlib_callback_value_inference(lsp):
    source = '''const direct = Array.map([" a "], String.trim)
const piped = [" a "] |> Array.map(String.trim)
'''
    assert not open_doc(lsp, URI, source).errors
    for name in ('direct =', 'piped ='):
        text = hover_text(lsp.hover(URI, *at(source, name)))
        assert 'string' in text and 'unknown' not in text, text


def test_capture_slots_are_optional(lsp):
    source = 'fn captures(re: RegExp) { RegExp.exec(re, "b") }\n'
    assert not open_doc(lsp, URI, source).errors
    text = hover_text(lsp.hover(URI, *at(source, 'captures(')))
    assert 'Option<Array<Option<string>>>' in text, text


def test_json_output_requires_absence_handling(lsp):
    source = 'const serialized = JSON.stringify(None)\n'
    assert not open_doc(lsp, URI, source).errors
    text = hover_text(lsp.hover(URI, *at(source, 'serialized =')))
    assert 'Option<string>' in text, text
    errors = open_doc(lsp, URI, 'const serialized: string = JSON.stringify(None)\n').errors
    assert errors, 'stringify cannot promise a string for undefined'


def test_nested_option_diagnostic_and_flatmap_inference(lsp):
    errors = open_doc(lsp, URI, 'const nested = Some(Some(1))\n').errors
    assert any('cannot distinguish' in error['message'] for error in errors), errors
    source = 'const chained = Option.flatMap(Some(1), (n) => Some(n + 1))\n'
    assert not open_doc(lsp, URI, source).errors
    text = hover_text(lsp.hover(URI, *at(source, 'chained =')))
    assert 'Option<number>' in text, text


def test_unrepresentable_flatten_is_not_suggested(lsp):
    from .conftest import completion_labels

    source = 'const value = Option.fla'
    open_doc(lsp, URI, source + '\n')
    labels = completion_labels(lsp.completion(URI, 0, len(source)))
    assert 'flatten' not in labels, labels
