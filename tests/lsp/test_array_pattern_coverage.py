import pytest

from .conftest import URI, open_doc


@pytest.mark.parametrize("arms, valid", [
    ("[] -> 0, [a, b, ..rest] -> 1", False),
    ("[] -> 0, [0, .._] -> 1", False),
    ("[] -> 0, [_, .._] when false -> 1", False),
    ("[] -> 0, [_] -> 1, [_, _, .._] -> 2", True),
    ("[..rest] -> 1", True),
])
def test_array_coverage(lsp, arms, valid):
    diagnostics = open_doc(lsp, URI, f"fn f(xs: Array<number>) {{ match xs {{ {arms} }} }}\n")
    assert (not diagnostics.errors) == valid


def test_nested_array_pattern_rejects_number(lsp):
    source = "enum State { Ready(Array<number>), Empty, }\nfn f(x: State) { match x { Ready([]) -> 0, Ready([[.._], .._]) -> 1, Empty -> 2 } }\n"
    diagnostics = open_doc(lsp, URI, source)
    assert any("array pattern used on non-array type `number`" in d["message"] for d in diagnostics.errors)
    assert any("non-exhaustive" in d["message"] for d in diagnostics.errors)
