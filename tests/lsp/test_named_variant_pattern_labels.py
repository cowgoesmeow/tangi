import pytest

from .conftest import URI, open_doc


@pytest.mark.parametrize("pattern, expected", [
    ("Ready { availble: count, label: text }", "unknown field `availble`"),
    ("Ready { available: count, available: other }", "duplicate field `available`"),
    ("Ready { label: text, available: count }", None),
])
def test_named_variant_labels(lsp, pattern, expected):
    source = f"type State = Ready {{ available: number, label: string }} | Empty\ntypealias Alias = State\nfn f(x: Alias) {{ match x {{ {pattern} -> 1, Empty -> 0 }} }}\n"
    diagnostics = open_doc(lsp, URI, source)
    if expected:
        assert any(expected in d["message"] for d in diagnostics.errors)
    else:
        assert not diagnostics.errors
