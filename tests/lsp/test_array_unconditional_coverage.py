import pytest

from .conftest import URI, open_doc


@pytest.mark.parametrize("guard, valid", [("", True), (" when false", False)])
def test_unconditional_array_coverage_avoids_product_budget(lsp, guard, valid):
    source = f"fn f(xs: Array<boolean>) {{ match xs {{ [] -> 0, [true, true, true, true, true, true, true, true] -> 1, [_, .._]{guard} -> 2 }} }}\n"
    diagnostics = open_doc(lsp, URI, source)
    assert (not diagnostics.errors) == valid
