import pytest

from .conftest import URI, open_doc


@pytest.mark.parametrize("guard, valid", [("", True), (" when false", False)])
def test_unconditional_array_coverage_avoids_product_budget(lsp, guard, valid):
    source = f"fn f(xs: Array<boolean>) {{ match xs {{ [] -> 0, [true, true, true, true, true, true, true, true] -> 1, [_, .._]{guard} -> 2 }} }}\n"
    diagnostics = open_doc(lsp, URI, source)
    assert (not diagnostics.errors) == valid


def test_nested_array_coverage_preserves_sibling_constraints(lsp):
    source = "fn f(xs: (Array<boolean>, boolean)) { match xs { ([], _) -> 0, ([true, .._], true) -> 1, ([false, .._], true) -> 2, ([_, .._], false) -> 3 } }\n"
    assert not open_doc(lsp, URI, source).errors


def test_rest_only_coverage_with_large_exact_pattern(lsp):
    elements = ", ".join(["true"] * 4096)
    source = f"fn f(xs: Array<boolean>) {{ match xs {{ [{elements}] -> 0, [.._] -> 1 }} }}\n"
    assert not open_doc(lsp, URI, source).errors
