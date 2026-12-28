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
