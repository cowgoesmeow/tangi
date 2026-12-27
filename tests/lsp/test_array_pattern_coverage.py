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
