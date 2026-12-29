"""Editor discovery for error-accumulating collection helpers."""

import pytest

from .conftest import URI, completion_labels, open_doc


@pytest.mark.parametrize("prefix,label", [
    ("Result.co", "collect"),
    ("Array.toM", "toMap"),
    ("Array.indexB", "indexBy"),
    ("Result.withE", "withError"),
    ("Array.partitionM", "partitionMap"),
    ("[Ok(1)] |> Result.co", "collect"),
    ("[1, 2] |> Array.partitionM", "partitionMap"),
    ("[Ok(1)] |> coll", "collect"),
    ("[1, 2] |> partitionM", "partitionMap"),
])
def test_collection_helper_completion(lsp, prefix, label):
    line = f"const result = {prefix}"
    open_doc(lsp, URI, line + "\n")
    labels = completion_labels(lsp.completion(URI, 0, len(line)))
    assert label in labels, labels
